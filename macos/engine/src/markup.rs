//! What a line says, from the SSML macOS hands a speech synthesizer extension.
//!
//! WoW on macOS speaks with `AVSpeechSynthesizer`, the addon's text as a plain string. macOS parses
//! any tags in that string itself and hands the extension SSML: the utterance's rate and volume as a
//! `<prosody>` around it, and every tag of the addon's (SAPI's: `<pitch middle="2">`, `<rate
//! speed="-1">`, `<bookmark mark="..."/>`) renamed `<unknown>`, its attributes kept:
//!
//! ```text
//! <speak><lang xml:lang="en-US"><prosody rate="160%" volume="-3.1dB">{sp:3}<unknown middle="2">
//! <unknown speed="-1">Hello &amp; <unknown mark="spwho:Bob-Realm"/>world</unknown></unknown>
//! </prosody></lang></speak>
//! ```
//!
//! That is macOS 26. macOS 27 reads no tags in a plain string: the same line's arrive escaped, as text
//! (`{sp:3}&lt;pitch middle=&quot;2&quot;&gt;Hello`), and are made tags again first (`restore_tags`).
//!
//! So a tag is read by its attributes, whatever its name: `speed`/`absspeed` is SAPI's rate,
//! `middle`/`absmiddle` its pitch, `level` its volume, `msec` a silence, `mark` a bookmark. Text
//! that was escaped (`&lt;pitch&gt;`) stays text otherwise, as with SAPI: a player's chat never becomes tags.
//! What comes out is what SAPI hands the Windows engine: runs of text that share their rate, pitch
//! and volume, silences and bookmarks.

/// SAPI's state for a run (as its tags set it: rate and pitch -10 to 10, volume 0 to 100) and the
/// utterance's own prosody (`speed` a factor, `semitones`, `gain` a factor).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub rate: i32,
    pub pitch: i32,
    pub volume: u32,
    pub speed: f32,
    pub semitones: f32,
    pub gain: f32,
}

impl Default for Level {
    fn default() -> Self {
        Level { rate: 0, pitch: 0, volume: 100, speed: 1.0, semitones: 0.0, gain: 1.0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub level: Level,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Say(Run),
    /// Milliseconds of silence.
    Silence(u32),
    Mark(String),
}

/// How deep tags nest at most (as SapiFix's parser): deeper ones are read as if not there.
const MAX_DEPTH: usize = 64;

/// The parts of a line, from the SSML macOS hands over.
pub fn parse(ssml: &str) -> Vec<Part> {
    let mut parser = Parser { stack: vec![Level::default()], parts: Vec::new() };
    parser.read(&restore_tags(ssml));
    parser.parts
}

/// macOS 27 no longer reads tags in a plain string: the addon's arrive escaped, as text to be read
/// out (`<speak>{sp:3}&lt;pitch middle=&quot;1&quot;&gt;Hi&lt;/pitch&gt;</speak>`). Those the line starts
/// with, before any word, are made tags again, and their end tags at the line's end; only the addon's
/// own (a known name with its known attributes). Anything after the first word stays text: chat.
fn restore_tags(ssml: &str) -> String {
    // macOS' own tags around the text: <speak>, <lang>, <prosody>, and their end tags.
    let mut start = 0;
    while ssml[start..].trim_start().starts_with('<') {
        let Some(end) = ssml[start..].find('>') else { return ssml.to_string() };
        start += end + 1;
    }
    let mut end = ssml.len();
    while ssml[start..end].trim_end().ends_with('>') {
        let Some(open) = ssml[start..end].rfind("</") else { break };
        end = start + open;
    }
    let mut lead = String::new();
    let mut body = &ssml[start..end];
    let mut opened: Vec<String> = Vec::new();
    loop {
        let trimmed = body.trim_start();
        if let Some(code) = trimmed.strip_prefix("{sp:")
            && let Some(close) = code.find('}')
            && code[..close].bytes().all(|b| b.is_ascii_digit()) {
                lead.push_str(&trimmed[..close + 5]);
                body = &code[close + 1..];
                continue;
            }
        let Some(rest) = trimmed.strip_prefix("&lt;") else { break };
        let Some(close) = rest.find("&gt;") else { break };
        let inner = decode(&rest[..close]);
        let Some(tag) = Tag::read(&inner).filter(|tag| !tag.closing && addons_own(tag)) else { break };
        lead.push_str(&format!("<{inner}>"));
        if !tag.empty {
            opened.push(tag.name);
        }
        body = &rest[close + 4..];
    }
    if lead.is_empty() {
        return ssml.to_string();
    }
    let mut tail = String::new();
    for name in &opened {
        let Some(before) = body.trim_end().strip_suffix(&format!("&lt;/{name}&gt;")) else { break };
        body = before;
        tail.insert_str(0, &format!("</{name}>"));
    }
    format!("{}{lead}{body}{tail}{}", &ssml[..start], &ssml[end..])
}

/// Whether a tag is one the addon writes: its name, with nothing but its own attributes.
fn addons_own(tag: &Tag) -> bool {
    let keys: &[&str] = match tag.name.as_str() {
        "pitch" => &["middle", "absmiddle"],
        "rate" => &["speed", "absspeed"],
        "volume" => &["level"],
        "bookmark" => &["mark"],
        _ => return false,
    };
    !tag.attributes.is_empty() && tag.attributes.iter().all(|(key, _)| keys.contains(&key.as_str()))
}

struct Parser {
    stack: Vec<Level>,
    parts: Vec<Part>,
}

impl Parser {
    fn top(&self) -> Level {
        *self.stack.last().expect("the stack always holds the outermost level")
    }

    fn read(&mut self, input: &str) {
        let mut rest = input;
        let mut text = String::new();
        while let Some(open) = rest.find('<') {
            text.push_str(&rest[..open]);
            let after = &rest[open..];
            // Comments, processing instructions, declarations: skipped.
            if let Some(body) = after.strip_prefix("<!--") {
                rest = body.find("-->").map_or("", |end| &body[end + 3..]);
                continue;
            }
            if after.starts_with("<?") || after.starts_with("<!") {
                rest = after.find('>').map_or("", |end| &after[end + 1..]);
                continue;
            }
            let Some(close) = after.find('>') else {
                // A lone '<': text.
                text.push('<');
                rest = &after[1..];
                continue;
            };
            let inner = &after[1..close];
            match Tag::read(inner) {
                Some(tag) => {
                    self.say(&decode(&text));
                    text.clear();
                    self.tag(&tag);
                }
                None => {
                    // Not a tag: kept as text.
                    text.push('<');
                    rest = &after[1..];
                    continue;
                }
            }
            rest = &after[close + 1..];
        }
        text.push_str(rest);
        self.say(&decode(&text));
    }

    /// Text in the current level: joined to the run before when that has the same level (with a
    /// space, as the Windows engine joins SAPI's fragments).
    fn say(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let level = self.top();
        if let Some(Part::Say(run)) = self.parts.last_mut()
            && run.level == level {
                if !run.text.ends_with(char::is_whitespace) && !text.starts_with(char::is_whitespace) {
                    run.text.push(' ');
                }
                run.text.push_str(text);
                return;
            }
        self.parts.push(Part::Say(Run { text: text.to_string(), level }));
    }

    fn tag(&mut self, tag: &Tag) {
        if tag.closing {
            if self.stack.len() > 1 {
                self.stack.pop();
            }
            return;
        }
        let mut level = self.top();
        let name = tag.name.as_str();
        // A bookmark: SAPI's <bookmark mark=.../> (macOS: <unknown mark=.../>) or SSML's <mark name=.../>.
        if let Some(mark) = tag.get("mark").or_else(|| if name == "mark" { tag.get("name") } else { None })
            && !mark.is_empty() {
                self.parts.push(Part::Mark(mark.to_string()));
            }
        // A silence: SAPI's <silence msec="300"/>, SSML's <break time="300ms"/>.
        let silence = tag.get("msec").and_then(|v| number(v).map(|ms| ms.max(0.0)))
            .or_else(|| if name == "break" { tag.get("time").and_then(duration_ms) } else { None });
        if let Some(ms) = silence
            && ms > 0.0 {
                self.parts.push(Part::Silence(ms.min(60_000.0) as u32));
            }
        // SAPI: <rate absspeed= speed=>, <pitch absmiddle= middle=>, <volume level=>.
        if let Some(rate) = sapi_adjust(level.rate, tag.get("absspeed"), tag.get("speed")) {
            level.rate = rate;
        }
        if let Some(pitch) = sapi_adjust(level.pitch, tag.get("absmiddle"), tag.get("middle")) {
            level.pitch = pitch;
        }
        if let Some(volume) = tag.get("level").and_then(number) {
            level.volume = volume.clamp(0.0, 100.0) as u32;
        }
        // SSML's <prosody>, as macOS writes the utterance's rate, pitch and volume.
        if name == "prosody" {
            if let Some(speed) = tag.get("rate").and_then(prosody_rate) {
                level.speed = (level.speed * speed).clamp(0.0, 10.0);
            }
            if let Some(semitones) = tag.get("pitch").and_then(prosody_pitch) {
                level.semitones += semitones;
            }
            if let Some(gain) = tag.get("volume").and_then(prosody_volume) {
                level.gain = (level.gain * gain).clamp(0.0, 4.0);
            }
        }
        if tag.empty {
            // SAPI's empty form (<volume level="50"/>) sets the rest of the enclosing tag's text.
            *self.stack.last_mut().expect("the stack always holds the outermost level") = level;
        } else if self.stack.len() < MAX_DEPTH {
            self.stack.push(level);
        } else {
            // Too deep: the tag counts as not there, its end tag too (a copy of the level to pop).
            let top = self.top();
            self.stack.pop();
            self.stack.push(top);
            self.stack.push(top);
        }
    }
}

/// SAPI's rate or pitch after a tag: `abs` sets it, `relative` adds to it, -10 to 10; None when the tag
/// has neither.
fn sapi_adjust(current: i32, abs: Option<&str>, relative: Option<&str>) -> Option<i32> {
    let abs = abs.and_then(number);
    let relative = relative.and_then(number);
    if abs.is_none() && relative.is_none() {
        return None;
    }
    let value = abs.unwrap_or(current as f32) + relative.unwrap_or(0.0);
    Some((value.round() as i32).clamp(-10, 10))
}

/// A number at the start of `value` (`"160.00002%"` is 160.00002; `"+2"` is 2; `"-8.7e-05dB"`
/// is -8.7e-05).
fn number(value: &str) -> Option<f32> {
    let value = value.trim();
    let bytes = value.as_bytes();
    let digits = |mut i: usize| {
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        i
    };
    let mut end = digits(usize::from(value.starts_with(['+', '-'])));
    // An exponent, when digits follow it: "1.6e+02".
    if end < bytes.len() && (bytes[end] == b'e' || bytes[end] == b'E') {
        let mut exponent = end + 1;
        if exponent < bytes.len() && (bytes[exponent] == b'+' || bytes[exponent] == b'-') {
            exponent += 1;
        }
        let after = digits(exponent);
        if after > exponent && bytes[exponent..after].iter().all(u8::is_ascii_digit) {
            end = after;
        }
    }
    value[..end].parse::<f32>().ok().filter(|v| v.is_finite())
}

/// SSML prosody rate as a factor: `"160%"` (macOS: 100% is the normal rate), `"+10%"`, a keyword or a
/// plain factor.
fn prosody_rate(value: &str) -> Option<f32> {
    let value = value.trim();
    let factor = match value {
        "x-slow" => 0.5,
        "slow" => 0.75,
        "medium" | "default" => 1.0,
        "fast" => 1.5,
        "x-fast" => 2.0,
        _ => {
            let n = number(value)?;
            if value.ends_with('%') {
                if value.starts_with(['+', '-']) { 1.0 + n / 100.0 } else { n / 100.0 }
            } else {
                n
            }
        }
    };
    // "0%" is the utterance at its slowest (AVSpeechUtterance rate 0).
    (factor >= 0.0).then_some(factor)
}

/// SSML prosody pitch in semitones: `"+20%"`, `"-50.0%"` (macOS: the utterance's pitch multiplier),
/// `"+2st"`, or a keyword.
fn prosody_pitch(value: &str) -> Option<f32> {
    let value = value.trim();
    let semitones = |factor: f32| (factor > 0.0).then(|| 12.0 * factor.log2());
    match value {
        "x-low" => Some(-6.0),
        "low" => Some(-3.0),
        "medium" | "default" => Some(0.0),
        "high" => Some(3.0),
        "x-high" => Some(6.0),
        _ if value.ends_with("st") => number(value),
        _ if value.ends_with('%') => semitones(1.0 + number(value)? / 100.0),
        _ => None,
    }
}

/// SSML prosody volume as a gain: `"-6.02dB"` (macOS: 20·log10 of the utterance's volume), a keyword,
/// or a number 0 to 100.
fn prosody_volume(value: &str) -> Option<f32> {
    let value = value.trim();
    match value {
        "silent" => Some(0.0),
        "x-soft" => Some(0.25),
        "soft" => Some(0.5),
        "medium" | "default" => Some(1.0),
        "loud" => Some(1.0),
        "x-loud" => Some(1.0),
        _ if value.to_ascii_lowercase().ends_with("db") => {
            // A volume of 0 is "-infdB" (20·log10 0) where a writer does not stop at -80 dB.
            if value.to_ascii_lowercase().starts_with("-inf") {
                return Some(0.0);
            }
            let db = number(value)?;
            Some(if db <= -80.0 { 0.0 } else { 10f32.powf(db / 20.0) })
        }
        _ => Some((number(value)? / 100.0).clamp(0.0, 1.0)),
    }
}

/// SSML break time: `"300ms"`, `"1.5s"`.
fn duration_ms(value: &str) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    let n = number(&value)?;
    if value.ends_with("ms") {
        Some(n)
    } else if value.ends_with('s') {
        Some(n * 1000.0)
    } else {
        Some(n)
    }
}

/// A tag: its name and attributes in lower case (values as they are, entities decoded).
struct Tag {
    name: String,
    closing: bool,
    empty: bool,
    attributes: Vec<(String, String)>,
}

impl Tag {
    /// `inner` is what is between '<' and '>'. None when it is no tag at all ("< 3", "<>").
    fn read(inner: &str) -> Option<Tag> {
        let (closing, inner) = match inner.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, inner),
        };
        let (empty, inner) = match inner.strip_suffix('/') {
            Some(rest) => (true, rest),
            None => (false, inner),
        };
        let name_end = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
        let name = &inner[..name_end];
        if name.is_empty() || !name.chars().next()?.is_alphabetic()
            || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
        {
            return None;
        }
        let mut attributes = Vec::new();
        let mut rest = inner[name_end..].trim_start();
        while !rest.is_empty() {
            let key_end = rest.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(rest.len());
            let key = rest[..key_end].to_ascii_lowercase();
            rest = rest[key_end..].trim_start();
            let value;
            if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                if let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') {
                    let body = &after[1..];
                    let end = body.find(quote).unwrap_or(body.len());
                    value = decode(&body[..end]);
                    rest = body.get(end + 1..).unwrap_or("");
                } else {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    value = decode(&after[..end]);
                    rest = &after[end..];
                }
            } else {
                value = String::new();
            }
            if !key.is_empty() {
                attributes.push((key, value));
            }
            rest = rest.trim_start();
        }
        Some(Tag { name: name.to_ascii_lowercase(), closing, empty, attributes })
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.attributes.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// XML's entities decoded: `&lt; &gt; &amp; &quot; &apos; &#N; &#xN;` (any other '&' stays).
pub fn decode(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let entity = after.find(';').filter(|&end| end <= 12).map(|end| (&after[1..end], end));
        let decoded = entity.and_then(|(name, end)| {
            let c = match name {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let code = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else if let Some(dec) = name.strip_prefix('#') {
                        dec.parse::<u32>().ok()
                    } else {
                        None
                    };
                    // Not NUL: no text the engine hands on may hold it.
                    code.filter(|c| *c != 0).and_then(char::from_u32)
                }
            };
            c.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(text: &str, level: Level) -> Part {
        Part::Say(Run { text: text.into(), level })
    }

    #[test]
    fn macos_ssml_of_the_addons_tags() {
        // As macOS 26 hands it over (measured): the addon's SAPI tags renamed <unknown>.
        let ssml = r#"<speak><lang xml:lang="en-US"><prosody rate="160.00002%" volume="-6.0206003dB">{sp:3}<unknown middle="2"><unknown speed="-1">Hello &amp; <unknown mark="spwho:Bob-Realm"/>world</unknown></unknown></prosody></lang></speak>"#;
        let parts = parse(ssml);
        let outer = Level { speed: 1.6000001, gain: 10f32.powf(-6.0206003 / 20.0), ..Level::default() };
        let inner = Level { pitch: 2, rate: -1, ..outer };
        assert_eq!(parts.len(), 4, "{parts:?}");
        assert_eq!(parts[0], say("{sp:3}", outer));
        assert_eq!(parts[1], say("Hello & ", inner));
        assert_eq!(parts[2], Part::Mark("spwho:Bob-Realm".into()));
        assert_eq!(parts[3], say("world", inner));
        if let Part::Say(run) = &parts[0] {
            assert!((run.level.gain - 0.5).abs() < 1e-4);
        }
    }

    #[test]
    fn macos_27_escaped_tags_of_the_addon() {
        let level = Level { pitch: 1, rate: -2, gain: 0.0, ..Level::default() };
        assert_eq!(parse(r#"<speak><prosody volume="-infdB">{sp:3}&lt;pitch middle=&quot;1&quot;&gt;&lt;rate speed=&quot;-2&quot;&gt;Stack now!&lt;/rate&gt;&lt;/pitch&gt;</prosody></speak>"#),
            vec![say("{sp:3}", Level { gain: 0.0, ..Level::default() }), say("Stack now!", level)]);
        assert_eq!(parse("<speak>&lt;bookmark mark=&quot;spwho:Bob-Realm&quot;/&gt;Hi there</speak>"),
            vec![Part::Mark("spwho:Bob-Realm".into()), say("Hi there", Level::default())]);
        // Chat after the first word stays chat, and so does what only looks like a tag.
        assert_eq!(parse("<speak>{sp:1}Hi &lt;pitch middle=&quot;9&quot;&gt; 5 &lt; 6</speak>"),
            vec![say(r#"{sp:1}Hi <pitch middle="9"> 5 < 6"#, Level::default())]);
        assert_eq!(parse("<speak>&lt;silence msec=&quot;60000&quot;/&gt;é</speak>"),
            vec![say(r#"<silence msec="60000"/>é"#, Level::default())]);
        for odd in ["", "<speak>", "<speak></speak>", "&lt;", "<speak>&lt;pitch", "<speak>{sp:</speak>", "</a>", "<", ">"] {
            parse(odd);
        }
    }

    #[test]
    fn escaped_text_stays_text() {
        // A player's chat, escaped: never tags (as with SAPI), whatever it looks like.
        let parts = parse(r#"<speak>{sp:1}&lt;Pitch Black&gt; LF &lt;bookmark mark="spmap:9:1:1:Bob=x,0,0,100,1"/&gt;&lt;silence msec="60000"/&gt; &lt;Guild Name&gt; 5 &lt; 6</speak>"#);
        assert_eq!(parts, vec![say(
            r#"{sp:1}<Pitch Black> LF <bookmark mark="spmap:9:1:1:Bob=x,0,0,100,1"/><silence msec="60000"/> <Guild Name> 5 < 6"#,
            Level::default())]);
    }

    #[test]
    fn numbers_as_macos_writes_them() {
        assert_eq!(number("160.00002%"), Some(160.00002));
        assert_eq!(number("1.6e+02%"), Some(160.0));
        assert!((number("-8.6858894e-05dB").unwrap() + 8.685_889e-5).abs() < 1e-10);
        assert_eq!(number("+2st"), Some(2.0));
        assert_eq!(number("2em"), Some(2.0));
        assert_eq!(number("x"), None);
        assert_eq!(prosody_volume("-infdB"), Some(0.0));
        assert_eq!(prosody_volume("-80.0dB"), Some(0.0));
        assert!((prosody_rate("1.6e+02%").unwrap() - 1.6).abs() < 1e-6);
    }

    #[test]
    fn sapi_semantics() {
        // absspeed then speed adds; clamped; volume absolute; silence; empty form sets the scope.
        let parts = parse(r#"<rate absspeed="4" speed="9">a</rate><volume level="150">b<silence msec="250"/><volume level="20"/>c</volume>d"#);
        assert_eq!(parts, vec![
            say("a", Level { rate: 10, ..Level::default() }),
            say("b", Level::default()),
            Part::Silence(250),
            say("c", Level { volume: 20, ..Level::default() }),
            say("d", Level::default()),
        ]);
    }

    #[test]
    fn unquoted_uppercase_and_unbalanced() {
        let parts = parse("<PITCH MIDDLE=5>x</pitch></rate></rate>y<rate speed='3'>z");
        assert_eq!(parts, vec![
            say("x", Level { pitch: 5, ..Level::default() }),
            say("y", Level::default()),
            say("z", Level { rate: 3, ..Level::default() }),
        ]);
    }

    #[test]
    fn ssml_marks_breaks_and_prosody() {
        let parts = parse(r#"<speak><mark name="a"/>one<break time="1.5s"/><prosody pitch="+100%" rate="x-slow" volume="-80.0dB">two</prosody></speak>"#);
        assert_eq!(parts[0], Part::Mark("a".into()));
        assert_eq!(parts[1], say("one", Level::default()));
        assert_eq!(parts[2], Part::Silence(1500));
        let Part::Say(run) = &parts[3] else { panic!() };
        assert_eq!(run.text, "two");
        assert!((run.level.semitones - 12.0).abs() < 1e-4);
        assert!((run.level.speed - 0.5).abs() < 1e-6);
        assert_eq!(run.level.gain, 0.0);
    }

    #[test]
    fn same_level_runs_join_with_a_space() {
        let parts = parse("<speak>a<unknown>b</unknown> c<!-- x -->d</speak>");
        assert_eq!(parts, vec![say("a b cd", Level::default())]);
    }

    #[test]
    fn entities() {
        assert_eq!(decode("&lt;&#65;&#x42;&amp;amp;&bogus; &"), "<AB&amp;&bogus; &");
        assert_eq!(decode("a&#0;b"), "a&#0;b");
    }

    #[test]
    fn deep_nesting_stays_balanced() {
        let mut ssml = String::new();
        for _ in 0..100 {
            ssml.push_str("<unknown speed=\"1\">");
        }
        ssml.push('x');
        for _ in 0..100 {
            ssml.push_str("</unknown>");
        }
        ssml.push('y');
        let parts = parse(&ssml);
        assert_eq!(parts.last(), Some(&say("y", Level::default())));
    }
}
