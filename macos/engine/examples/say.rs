//! Says a line with an installed voice into a WAV file, as the extension would, without it:
//!
//! ```text
//! cargo run --release --example say -- "<root>" orc_male '<speak>{sp:4}For the Horde!</speak>' out.wav
//! ```
//!
//! `<root>` is the voices' folder (`~/Library/Application Support/Spoken Players Voicepack`).

use std::ffi::c_void;
use std::io::Write;
use std::path::Path;

extern "C" fn collect(context: *mut c_void, samples: *const f32, count: usize) -> bool {
    let out = unsafe { &mut *(context as *mut Vec<f32>) };
    if count > 0 {
        out.extend_from_slice(unsafe { std::slice::from_raw_parts(samples, count) });
    }
    true
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 5 {
        eprintln!("usage: say <root> <model> <ssml or text> <out.wav>");
        std::process::exit(2);
    }
    let (root, model, ssml, wav) = (&args[1], &args[2], &args[3], &args[4]);
    spoken_voice_mac::init(Path::new(root), Some(&Path::new(root).join("logs")), 16384);
    let ssml = if ssml.trim_start().starts_with("<speak") { ssml.clone() } else { format!("<speak>{ssml}</speak>") };
    let mut samples: Vec<f32> = Vec::new();
    let started = std::time::Instant::now();
    let spoken = spoken_voice_mac::speak(model, &ssml, spoken_voice_mac::Sink {
        write: collect,
        context: &mut samples as *mut Vec<f32> as *mut c_void,
    });
    if !spoken {
        eprintln!("no voice {model} in {root}");
        std::process::exit(1);
    }
    let rate = spoken_voice_mac::OUTPUT_RATE;
    println!("{} samples ({:.2} s of audio) in {:?}", samples.len(), samples.len() as f32 / rate as f32, started.elapsed());
    let data: Vec<u8> = samples.iter().flat_map(|s| ((s * 32767.0) as i16).to_le_bytes()).collect();
    let mut file = std::fs::File::create(wav).expect("the WAV file");
    let mut header = Vec::new();
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&(rate * 2).to_le_bytes());
    header.extend_from_slice(&2u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&(data.len() as u32).to_le_bytes());
    file.write_all(&header).and_then(|_| file.write_all(&data)).expect("writing the WAV file");
}
