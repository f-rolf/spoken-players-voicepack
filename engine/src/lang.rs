//! Which language a chat line is in, for the voices that have a Spanish twin (a model folder of the
//! same name with `.es` after it: `voices\orc_male.es` beside `voices\orc_male`), and the line as the
//! Spanish model should be given it.
//!
//! Game chat is not written text: typos, missing accents, regional slang, and gaming shorthand that
//! every language shares ("gg", "lfm tank", "inv pls"). So a small neural network reads each line
//! letter by letter (engine/langid/train.py trained it on chat in English, Spanish, Portuguese, French and
//! German, roughened the way players type, and on lines of shorthand alone): each byte becomes a
//! vector, convolutions 3, 5 and 7 bytes wide look at the letters around each place, the strongest
//! of each over the line go through a hidden layer to a chance for each: English, Spanish, no
//! language, Portuguese, French, German (only Spanish has voices; the rest stay English). A line is Spanish only
//! when Spanish is clearly likeliest (`THRESHOLD`); anything unclear, shorthand alone included,
//! stays English: gaming shorthand is English, and English is what the voices said before there
//! were Spanish ones. Its weights (`langid.bin`, ~600 KB) are built into the engine.

use std::sync::OnceLock;

include!("lang_model.rs");

const BOUNDARY: usize = 256;
const PAD: usize = 257;
const MAX_BYTES: usize = 256;

/// The network as train.py wrote it.
struct Net {
    embed: usize,
    filters: usize,
    hidden: usize,
    classes: usize,
    widths: Vec<usize>,
    embedding: Vec<f32>,             // [258][embed]
    convs: Vec<(Vec<f32>, Vec<f32>)>, // per width: weight [filters][embed][width], bias [filters]
    hidden_w: Vec<f32>,              // [hidden][filters * widths]
    hidden_b: Vec<f32>,
    out_w: Vec<f32>,                 // [classes][hidden]
    out_b: Vec<f32>,
}

fn net() -> Option<&'static Net> {
    static NET: OnceLock<Option<Net>> = OnceLock::new();
    NET.get_or_init(|| read_net(include_bytes!("langid.bin"))).as_ref()
}

fn read_net(blob: &[u8]) -> Option<Net> {
    let rest = blob.strip_prefix(b"SPLID1\0\0")?;
    let mut at = 0usize;
    let word = |at: &mut usize| -> Option<u32> {
        let bytes = rest.get(*at..*at + 4)?;
        *at += 4;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let vocab = word(&mut at)? as usize;
    let (embed, filters, count, hidden, classes) =
        (word(&mut at)? as usize, word(&mut at)? as usize, word(&mut at)? as usize, word(&mut at)? as usize, word(&mut at)? as usize);
    let widths: Vec<usize> = (0..count).map(|_| word(&mut at).map(|w| w as usize)).collect::<Option<_>>()?;
    let floats = |at: &mut usize, n: usize| -> Option<Vec<f32>> {
        let bytes = rest.get(*at..*at + n * 4)?;
        *at += n * 4;
        Some(bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect())
    };
    if vocab != 258 {
        return None;
    }
    let embedding = floats(&mut at, vocab * embed)?;
    let mut convs = Vec::new();
    for &w in &widths {
        convs.push((floats(&mut at, filters * embed * w)?, floats(&mut at, filters)?));
    }
    let hidden_w = floats(&mut at, hidden * filters * widths.len())?;
    let hidden_b = floats(&mut at, hidden)?;
    let out_w = floats(&mut at, classes * hidden)?;
    let out_b = floats(&mut at, classes)?;
    (at == rest.len()).then_some(Net { embed, filters, hidden, classes, widths, embedding, convs, hidden_w, hidden_b, out_w, out_b })
}

/// A line as the network reads it: lower case, ’ as ', spaces squeezed. As train.py's normalize().
fn normalize(text: &str) -> String {
    let lower = text.replace('\u{2019}', "'").to_lowercase();
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The chances the network gives a line: English, Spanish, no language. As train.py's forward().
pub fn chances(text: &str) -> Option<Vec<f32>> {
    let net = net()?;
    let normal = normalize(text);
    let bytes = normal.as_bytes();
    let mut ids = Vec::with_capacity(MAX_BYTES + 2);
    ids.push(BOUNDARY);
    ids.extend(bytes[..bytes.len().min(MAX_BYTES)].iter().map(|&b| b as usize));
    ids.push(BOUNDARY);
    let widest = net.widths.iter().copied().max().unwrap_or(1);
    while ids.len() < widest {
        ids.push(PAD);
    }
    let length = ids.len();
    let e = net.embed;
    let mut pooled = Vec::with_capacity(net.filters * net.widths.len());
    for (w, (weight, bias)) in net.widths.iter().copied().zip(&net.convs) {
        for f in 0..net.filters {
            let mut best = 0f32; // after ReLU nothing is below 0
            let kernel = &weight[f * e * w..(f + 1) * e * w];
            for t in 0..=length - w {
                let mut sum = bias[f];
                for d in 0..e {
                    let row = &kernel[d * w..(d + 1) * w];
                    for k in 0..w {
                        sum += row[k] * net.embedding[ids[t + k] * e + d];
                    }
                }
                if sum > best {
                    best = sum;
                }
            }
            pooled.push(best);
        }
    }
    let inputs = pooled.len();
    let hidden: Vec<f32> = (0..net.hidden).map(|h| {
        let row = &net.hidden_w[h * inputs..(h + 1) * inputs];
        (net.hidden_b[h] + row.iter().zip(&pooled).map(|(a, b)| a * b).sum::<f32>()).max(0.0)
    }).collect();
    let logits: Vec<f32> = (0..net.classes).map(|c| {
        let row = &net.out_w[c * net.hidden..(c + 1) * net.hidden];
        net.out_b[c] + row.iter().zip(&hidden).map(|(a, b)| a * b).sum::<f32>()
    }).collect();
    let top = logits.iter().copied().fold(f32::MIN, f32::max);
    let exp: Vec<f32> = logits.iter().map(|l| (l - top).exp()).collect();
    let sum: f32 = exp.iter().sum();
    Some(exp.iter().map(|x| x / sum).collect())
}

/// The chance the network gives a line of being Spanish (0 without the network).
pub fn spanish_chance(text: &str) -> f32 {
    chances(text).and_then(|c| c.get(1).copied()).unwrap_or(0.0)
}

/// Whether a line is Spanish: only when it clearly is (its chance above `THRESHOLD`).
pub fn is_spanish(text: &str) -> bool {
    spanish_chance(text) > THRESHOLD
}

/// Chat shorthand of Spanish players, and the English shorthand they use, as a Spanish voice should
/// say it (in a Spanish line only): "q" is "que", "xq" "porque", "gg" "ge ge" as they say it.
const SHORTHAND: &[(&str, &str)] = &[
    ("afk", "a efe ka"), ("bn", "bien"), ("brb", "ya vuelvo"), ("d", "de"), ("dnd", "dónde"),
    ("dps", "de pe ese"), ("finde", "fin de semana"), ("gg", "ge ge"), ("grax", "gracias"),
    ("grcs", "gracias"), ("inv", "invita"), ("k", "que"), ("lfg", "busco grupo"), ("lfm", "busco más"),
    ("msj", "mensaje"), ("np", "de nada"), ("ns", "no sé"), ("nse", "no sé"), ("ntp", "no te preocupes"),
    ("ok", "okey"), ("pls", "plis"), ("plz", "plis"), ("porfa", "por favor"), ("porq", "porque"),
    ("pq", "porque"), ("q", "que"), ("salu2", "saludos"), ("tambn", "también"), ("tb", "también"),
    ("thx", "gracias"), ("tmb", "también"), ("tqm", "te quiero mucho"), ("ty", "gracias"),
    ("wtf", "qué carajo"), ("x", "por"), ("xa", "para"), ("xd", "equis de"), ("xfa", "por favor"),
    ("xq", "porque"),
];

/// `text` with Spanish and gaming shorthand written out as a Spanish voice should say it.
pub fn spanish_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut word = String::new();
    let put = |word: &mut String, out: &mut String| {
        if !word.is_empty() {
            let lower = word.to_lowercase();
            match SHORTHAND.binary_search_by(|(key, _)| key.cmp(&lower.as_str())) {
                Ok(at) => out.push_str(SHORTHAND[at].1),
                Err(_) => out.push_str(word),
            }
            word.clear();
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() {
            word.push(c);
        } else {
            put(&mut word, &mut out);
            out.push(c);
        }
    }
    put(&mut word, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_and_table() {
        assert!(net().is_some(), "langid.bin did not load");
        assert!(SHORTHAND.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn shorthand_alone_is_english() {
        for line in ["gg", "lfm tank sm", "inv pls", "afk 5", "xD", "ok", "ty all", "need", "+1", "brb"] {
            assert!(!is_spanish(line), "{line:?} came out Spanish ({})", spanish_chance(line));
        }
    }

    #[test]
    fn spanish_written_out() {
        assert_eq!(spanish_text("q tal, inv pls xq voy"), "que tal, invita plis porque voy");
        assert_eq!(spanish_text("GG!"), "ge ge!");
    }

    /// The labelled test lines (engine/langid/data/test*.tsv): what train.py reported, here too.
    #[test]
    fn test_set() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("langid").join("data");
        let mut files: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("test") && n.ends_with(".tsv")))
            .collect();
        files.sort();
        let text: String = files.iter().filter_map(|p| std::fs::read_to_string(p).ok()).collect::<Vec<_>>().join("\n");
        let (mut right, mut total) = (0usize, 0usize);
        let mut english_as_spanish = 0usize;
        for line in text.lines() {
            let Some((label, chat)) = line.split_once('\t') else { continue };
            let spanish = is_spanish(chat);
            let want = label == "es";
            total += 1;
            if spanish == want { right += 1 } else if spanish { english_as_spanish += 1 }
        }
        println!("test set: {right} of {total} right, {english_as_spanish} read in Spanish that should not be");
        // As train.py found, give or take a line its float arithmetic tips the other way.
        assert_eq!(total, TEST_TOTAL);
        assert!(right.abs_diff(TEST_RIGHT) <= 1 && english_as_spanish.abs_diff(TEST_WRONG_SPANISH) <= 1,
            "differs from train.py's: {TEST_RIGHT} right, {TEST_WRONG_SPANISH} wrongly Spanish");
    }
}
