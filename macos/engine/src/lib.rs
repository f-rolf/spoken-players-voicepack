//! Spoken Players' speech engine for macOS: the Windows engine's speaking (engine/src/lib.rs), for
//! the voices' speech synthesizer extension (macos/Voices), which calls it through the C functions at
//! the end (include/spoken_voice.h).
//!
//! The models, their speakers, the speaker code (`{sp:3}`), the group map and hidden senders
//! (`spmap:`/`spwho:` bookmarks), rate, pitch and volume and the model cache work as on Windows
//! (DOCS.md). What differs: the text comes as SSML (markup.rs), the installed voices are the model
//! folders in `<root>/voices` (no registry), audio goes out as 32-bit float samples at 22,050 Hz, and
//! loading ahead starts after a process's first line (macOS loads the extension also just to list
//! the voices).

mod log;
pub mod markup;

use markup::{Part, Run};
use sherpa_onnx::{GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig, OfflineTtsVitsModelConfig};
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The rate the extension's audio goes out at: the models' own (all 48 are 22,050 Hz). A model of
/// another rate is resampled to it.
pub const OUTPUT_RATE: u32 = 22050;

// ---- Where things are ----

struct Setup {
    /// `<root>/voices/<model>` (model.onnx, tokens.txt, voice.json) and `<root>/espeak-ng-data`.
    root: PathBuf,
    /// The Mac's RAM in MB, for how many models stay loaded.
    ram_mb: u64,
}

static SETUP: OnceLock<Setup> = OnceLock::new();

/// Where the voices are, and the log; the first call decides.
pub fn init(root: &Path, log_dir: Option<&Path>, ram_mb: u64) {
    if let Some(dir) = log_dir {
        log::open(dir.to_path_buf());
    }
    let mut first = false;
    SETUP.get_or_init(|| {
        first = true;
        Setup { root: root.to_path_buf(), ram_mb }
    });
    if first {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        log::write(&format!("engine loaded into {exe}; voices in {}; {} MB of RAM", root.display(), ram_mb));
    }
}

fn root() -> Option<&'static Path> {
    SETUP.get().map(|s| s.root.as_path())
}

fn voices_dir() -> Option<PathBuf> {
    root().map(|r| r.join("voices"))
}

fn data_dir() -> Option<PathBuf> {
    root().map(|r| r.join("espeak-ng-data"))
}

// ---- The voices ----

/// The race models' folder names (before _male / _female) and what their voices are called
/// (engine/tools/VoiceNames.ps1, $RaceNames).
const RACE_NAMES: &[(&str, &str)] = &[
    ("human", "Human"), ("dwarf", "Dwarf"), ("nightelf", "Night Elf"), ("gnome", "Gnome"), ("skyborne", "Skyborne"),
    ("orc", "Orc"), ("undead", "Undead"), ("tauren", "Tauren"), ("troll", "Troll"), ("bloodelf", "Blood Elf"),
    ("voidelf", "Void Elf"), ("nightborne", "Nightborne"), ("darkiron", "Dark Iron"), ("earthen", "Earthen"),
    ("mechagnome", "Mechagnome"), ("zandalari", "Zandalari"), ("kultiran", "Kul Tiran"), ("draenei", "Draenei"),
    ("worgen", "Worgen"), ("goblin", "Goblin"), ("pandaren", "Pandaren"), ("vulpera", "Vulpera"),
    ("dracthyr", "Dracthyr"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gender {
    Male = 1,
    Female = 2,
}

/// "Title Case" as PowerShell's ToTitleCase does it for these names.
fn title_case(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A model folder's voice, as the Windows setup names it (VoiceNames.ps1, Get-ModelVoice): "Spoken
/// Players Orc Male", "Spoken Players Leader Voices", "Spoken Players Dwarf Male Quests". The addon
/// knows a model's speakers by this name. None for a folder that is no voice.
pub fn voice_name(model: &str) -> Option<(String, Gender)> {
    match model {
        "leaders" => return Some(("Spoken Players Leader Voices".into(), Gender::Male)),
        "murloc" => return Some(("Spoken Players Murlocs".into(), Gender::Male)),
        _ => {}
    }
    let mut fields = model.splitn(3, '_');
    let race = fields.next()?;
    let sex = fields.next()?;
    let variant = fields.next();
    let race = RACE_NAMES.iter().find(|(id, _)| *id == race)?.1;
    let gender = match sex {
        "male" => Gender::Male,
        "female" => Gender::Female,
        _ => return None,
    };
    let mut name = format!("Spoken Players {race} {}", title_case(sex));
    if let Some(variant) = variant.filter(|v| !v.is_empty()) {
        name.push(' ');
        name.push_str(&title_case(&variant.replace('_', " ")));
    }
    Some((name, gender))
}

/// An installed voice: its model folder's name, its voice's name and gender.
#[derive(Debug, Clone)]
pub struct Installed {
    pub model: String,
    pub name: String,
    pub gender: Gender,
}

/// The voices installed: the folders in `<root>/voices` with a model (the app puts `model.onnx` in
/// place only once it is whole and checked), by name.
pub fn installed() -> Vec<Installed> {
    let Some(dir) = voices_dir() else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut voices: Vec<Installed> = entries
        .flatten()
        .filter_map(|entry| {
            let model = entry.file_name().to_str()?.to_string();
            let path = entry.path();
            if !path.join("model.onnx").is_file() || !path.join("tokens.txt").is_file() {
                return None;
            }
            let (name, gender) = voice_name(&model)?;
            Some(Installed { model, name, gender })
        })
        .collect();
    voices.sort_by(|a, b| a.name.cmp(&b.name));
    voices
}

/// The model of the voice named `name` (as the group map names voices), among those installed.
fn model_named(name: &str) -> Option<String> {
    installed().into_iter().find(|v| v.name.eq_ignore_ascii_case(name)).map(|v| v.model)
}

// ---- The models ----

/// A loaded model, shared by every line spoken with it; one line at a time per model.
struct Model {
    tts: OfflineTts,
    sample_rate: u32,
    speakers: i32,
    busy: Mutex<()>,
}

/// One model's place in the cache: the model once loaded (None before, or after it was unloaded to
/// make room), and when it was last asked for. Each model loads under its own lock, so a model being
/// loaded holds up only the lines waiting for that model.
struct Slot {
    model: Mutex<Option<Arc<Model>>>,
    used: AtomicU64,
}

/// Ticks for "last asked for": a count, not a time. Lines' ticks start above AHEAD_TICKS; a model
/// loaded ahead and not asked for since stays below, so it is the first to make room.
const AHEAD_TICKS: u64 = 1 << 16;

fn slots() -> &'static Mutex<HashMap<String, Arc<Slot>>> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Arc<Slot>>>> = OnceLock::new();
    SLOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn slot(key: &str) -> Option<Arc<Slot>> {
    Some(slots().lock().ok()?.entry(key.to_string())
        .or_insert_with(|| Arc::new(Slot { model: Mutex::new(None), used: AtomicU64::new(0) }))
        .clone())
}

static CLOCK: AtomicU64 = AtomicU64::new(AHEAD_TICKS);

/// Models loaded, counting one being loaded.
fn loaded_count(map: &HashMap<String, Arc<Slot>>) -> usize {
    map.values().filter(|slot| slot.model.try_lock().map(|model| model.is_some()).unwrap_or(true)).count()
}

/// What a loaded model takes in RAM, about (as on Windows).
const MODEL_MB: u64 = 110;

/// How many models stay loaded at once: as many as fit in a tenth of the Mac's RAM (8 GB: 7, 16 GB:
/// 14, 32 GB: 29), at least 2, as on Windows. A file `MaxModels` in the voices' folder holding a
/// number sets it instead.
fn max_models() -> usize {
    static MAX: OnceLock<usize> = OnceLock::new();
    *MAX.get_or_init(|| {
        let chosen = root()
            .and_then(|r| std::fs::read_to_string(r.join("MaxModels")).ok())
            .and_then(|text| text.trim().parse::<usize>().ok())
            .filter(|n| *n > 0);
        let ram_mb = SETUP.get().map_or(8192, |s| s.ram_mb.max(1024));
        let (count, why) = match chosen {
            Some(count) => (count, "MaxModels".to_string()),
            None => (((ram_mb / 10 / MODEL_MB).max(2)) as usize, format!("a tenth of {} GB of RAM", (ram_mb + 512) / 1024)),
        };
        log::write(&format!("keeps up to {count} model(s) loaded ({why}, ~{} MB)", count as u64 * MODEL_MB));
        count
    })
}

/// Over the limit, the models asked for longest ago are unloaded, but never `keep` (the one just
/// loaded), one being loaded or one speaking.
fn make_room(keep: &str) {
    let Ok(map) = slots().lock() else { return };
    let mut count = loaded_count(&map);
    let limit = max_models();
    while count > limit {
        let oldest = map.iter()
            .filter(|(key, slot)| key.as_str() != keep && slot.model.try_lock().is_ok_and(|model| {
                model.as_ref().is_some_and(|m| m.busy.try_lock().is_ok())
            }))
            .min_by_key(|(_, slot)| slot.used.load(Ordering::Relaxed));
        let Some((key, slot)) = oldest else { break };
        let Ok(mut model) = slot.model.try_lock() else { break };
        *model = None;
        drop(model);
        count -= 1;
        log::write(&format!("unloaded {key} to make room ({count} model(s) now, up to {limit})"));
    }
}

/// Piper's sampling for a model whose voice.json does not set it (as on Windows).
const NOISE_SCALE: f32 = 0.6;
const NOISE_W: f32 = 0.65;
const LENGTH_SCALE: f32 = 1.0;

/// A number from the model's voice.json (`"inference": {"noise_scale": 0.6, ...}`), else `default`.
fn inference(info: &str, key: &str, default: f32) -> f32 {
    let Some(at) = info.find(&format!("\"{key}\"")) else { return default };
    let rest = info[at + key.len() + 2..].trim_start().strip_prefix(':').unwrap_or("").trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(rest.len());
    rest[..end].parse().ok().filter(|v: &f32| v.is_finite() && *v >= 0.0).unwrap_or(default)
}

/// The model for a line: from the cache, or loaded now.
fn load_model(model: &str) -> Option<Arc<Model>> {
    if model.is_empty() || model.contains(['/', '\\']) || model.starts_with('.') {
        return None;
    }
    let slot = slot(model)?;
    slot.used.store(CLOCK.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
    let waited = Instant::now();
    let mut cell = match slot.model.try_lock() {
        Ok(cell) => cell,
        Err(TryLockError::WouldBlock) => slot.model.lock().ok()?,
        Err(TryLockError::Poisoned(_)) => return None,
    };
    if waited.elapsed().as_millis() >= 10 {
        log::write(&format!("waited {:?} for {model} to finish loading", waited.elapsed()));
    }
    if let Some(loaded) = cell.as_ref() {
        return Some(loaded.clone());
    }
    let loaded = {
        let _loading = Counted::new(&LOADING);
        create_model(model, false)
    }?;
    *cell = Some(loaded.clone());
    drop(cell);
    make_room(model);
    Some(loaded)
}

/// Loads a model from its folder (`ahead`: for the preloader, which only the log tells apart).
fn create_model(model: &str, ahead: bool) -> Option<Arc<Model>> {
    let dir = voices_dir()?.join(model);
    let data = data_dir()?;
    let ahead = if ahead { " ahead" } else { "" };
    log::write(&format!("loading {model}{ahead} ..."));
    let started = Instant::now();
    let info = std::fs::read_to_string(dir.join("voice.json")).unwrap_or_default();
    let (noise_scale, noise_w, length_scale) = (inference(&info, "noise_scale", NOISE_SCALE),
        inference(&info, "noise_w", NOISE_W), inference(&info, "length_scale", LENGTH_SCALE));
    let config = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            vits: OfflineTtsVitsModelConfig {
                model: Some(dir.join("model.onnx").to_string_lossy().into_owned()),
                tokens: Some(dir.join("tokens.txt").to_string_lossy().into_owned()),
                data_dir: Some(data.to_string_lossy().into_owned()),
                noise_scale,
                noise_scale_w: noise_w,
                length_scale,
                ..Default::default()
            },
            num_threads: 2,
            debug: false,
            provider: Some("cpu".into()),
            ..Default::default()
        },
        // One sentence per callback, so speech starts as soon as the first sentence is made.
        max_num_sentences: 1,
        ..Default::default()
    };
    let Some(tts) = OfflineTts::create(&config) else {
        log::write(&format!("could not load the model in {} (espeak data: {})", dir.display(), data.display()));
        return None;
    };
    let sample_rate = u32::try_from(tts.sample_rate()).ok().filter(|r| *r > 0).unwrap_or(OUTPUT_RATE);
    let speakers = tts.num_speakers().max(1);
    log::write(&format!("loaded {model}{ahead}: {sample_rate} Hz, {speakers} speaker(s), noise {noise_scale}/{noise_w}, {:?}",
        started.elapsed()));
    Some(Arc::new(Model { tts, sample_rate, speakers, busy: Mutex::new(()) }))
}

// ---- Loading ahead: the usage record and the preloader (as on Windows; DOCS.md) ----

/// Counts itself in a counter while it lives (a panic included).
struct Counted(&'static AtomicU32);

impl Counted {
    fn new(counter: &'static AtomicU32) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Counted(counter)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Lines being spoken, and models being loaded for a line: the preloader waits while there are any.
static SPEAKING: AtomicU32 = AtomicU32::new(0);
static LOADING: AtomicU32 = AtomicU32::new(0);
/// When a line last started or ended, in ms since the engine was loaded.
static LAST_LINE: AtomicU64 = AtomicU64::new(0);

fn since_start_ms() -> u64 {
    log::start().elapsed().as_millis() as u64
}

/// How long after a process's first line the preloader starts. On Windows it is a minute after the
/// game loads the engine; here the extension starts with the game's first line, which comes once the
/// game is up.
const PRELOAD_AFTER: Duration = Duration::from_secs(20);
/// How long no line must have started or ended before the preloader loads a model, and its pause
/// between two models.
const QUIET_MS: u64 = 1500;
const BETWEEN: Duration = Duration::from_millis(500);
/// How often lines spoken are added to the usage record.
const SAVE_EVERY: Duration = Duration::from_secs(30);
/// A line's weight in the record halves in this many days: often counts, lately more.
const HALF_LIFE_DAYS: f64 = 7.0;

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Whether loading ahead is on: unless a file `Preload` in the voices' folder holds 0.
fn preload_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let off = root()
            .and_then(|r| std::fs::read_to_string(r.join("Preload")).ok())
            .is_some_and(|text| text.trim() == "0");
        if off {
            log::write("loading ahead is off (Preload is 0)");
        }
        !off
    })
}

/// One model's entry in the usage record: its score (lines spoken, each halving in weight every
/// HALF_LIFE_DAYS), all its lines, and when it last spoke (Unix seconds).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Usage {
    score: f64,
    lines: u64,
    last: u64,
}

impl Usage {
    fn score_at(&self, now: u64) -> f64 {
        self.score * 0.5f64.powf(now.saturating_sub(self.last) as f64 / 86400.0 / HALF_LIFE_DAYS)
    }
}

/// The record beside the log (usage.txt): shared by every process of the extension.
fn usage_path() -> Option<PathBuf> {
    log::folder().map(|folder| folder.join("usage.txt"))
}

/// Lines spoken since the record was last written, by model: (lines, when the last).
fn unsaved() -> &'static Mutex<HashMap<String, (u64, u64)>> {
    static UNSAVED: OnceLock<Mutex<HashMap<String, (u64, u64)>>> = OnceLock::new();
    UNSAVED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn note_use(model: &str) {
    if !preload_on() {
        return;
    }
    if let Ok(mut unsaved) = unsaved().lock() {
        let entry = unsaved.entry(model.to_string()).or_default();
        entry.0 += 1;
        entry.1 = now_secs();
    }
}

/// The record as written: `score <tab> lines <tab> last <tab> model` a model.
fn parse_usage(text: &str) -> HashMap<String, Usage> {
    let mut record = HashMap::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [score, lines, last, model] = fields[..] else { continue };
        let (Ok(score), Ok(lines), Ok(last)) = (score.parse::<f64>(), lines.parse::<u64>(), last.parse::<u64>()) else {
            continue;
        };
        if score.is_finite() && score >= 0.0 && !model.is_empty() {
            record.insert(model.to_string(), Usage { score, lines, last });
        }
    }
    record
}

fn read_usage() -> HashMap<String, Usage> {
    usage_path().and_then(|path| std::fs::read_to_string(path).ok()).map(|text| parse_usage(&text)).unwrap_or_default()
}

fn is_installed(model: &str) -> bool {
    voices_dir().is_some_and(|dir| dir.join(model).join("model.onnx").is_file())
}

/// Adds the lines spoken since to the record and writes it anew (through a file of its own, renamed
/// over it), leaving out models no longer installed or not heard for weeks.
fn save_usage() {
    let pending = match unsaved().lock() {
        Ok(mut unsaved) if !unsaved.is_empty() => std::mem::take(&mut *unsaved),
        _ => return,
    };
    let Some(path) = usage_path() else { return };
    // One process at a time: each speaking app has the extension's process of its own, all with this record.
    let _lock = log::Lock::new(&path.with_extension("lock"));
    let now = now_secs();
    let mut record = read_usage();
    for (model, (lines, last)) in pending {
        let usage = record.entry(model).or_default();
        let at = last.max(usage.last);
        usage.score = usage.score_at(at) + lines as f64;
        usage.lines += lines;
        usage.last = at;
    }
    let mut entries: Vec<_> = record.into_iter()
        .filter(|(model, usage)| usage.score_at(now) >= 0.01 && is_installed(model))
        .collect();
    entries.sort_by(|a, b| b.1.score_at(now).total_cmp(&a.1.score_at(now)));
    let mut text = String::from("# Spoken Players: the voices' models by use, for loading the likeliest ahead. Score (lines, \
        each weighing half as much a week on), lines, last spoken (Unix time), model.\n");
    for (model, usage) in &entries {
        text.push_str(&format!("{:.3}\t{}\t{}\t{model}\n", usage.score, usage.lines, usage.last));
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, &path)).is_err() {
        let _ = std::fs::remove_file(&temporary);
        log::write(&format!("could not write {}", path.display()));
    }
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
}
/// QOS_CLASS_UTILITY: below every line's work, without the disk throttling of background.
const QOS_CLASS_UTILITY: u32 = 0x11;

/// Starts the preloader's thread, once per process, at its first line.
fn start_preloader() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) || !preload_on() {
        return;
    }
    let after = since_start_ms() + PRELOAD_AFTER.as_millis() as u64;
    let started = std::thread::Builder::new().name("spoken model preloader".into()).spawn(move || {
        if std::panic::catch_unwind(|| preloader(after)).is_err() {
            log::write("panic in the preloader: no more loading ahead in this process");
        }
    });
    if started.is_err() {
        log::write("could not start the preloader: models load on their first lines");
    }
}

/// Sleeps `duration`, writing the usage record whenever it is due.
fn idle(duration: Duration, saved: &mut Instant) {
    std::thread::sleep(duration);
    if saved.elapsed() >= SAVE_EVERY {
        save_usage();
        *saved = Instant::now();
    }
}

/// The preloader: at low priority, waits until `after` (ms since the engine was loaded), then loads
/// the models in the usage record, most used first, one at a time, each only while no line is being
/// spoken or loading its model and none has for QUIET_MS, and only while the model limit leaves room;
/// it never unloads one to make room. Then it keeps writing the record.
fn preloader(after: u64) {
    unsafe {
        pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
    }
    let mut saved = Instant::now();
    while since_start_ms() < after {
        idle(Duration::from_secs(1), &mut saved);
    }
    save_usage();
    saved = Instant::now();
    let now = now_secs();
    let mut record: Vec<_> = read_usage().into_iter().filter(|(model, _)| is_installed(model)).collect();
    record.sort_by(|a, b| b.1.score_at(now).total_cmp(&a.1.score_at(now)));
    let limit = max_models();
    let loaded = slots().lock().map(|map| loaded_count(&map)).unwrap_or(limit);
    log::write(&format!("loading ahead: {} model(s) in the usage record ({}), {loaded} of up to {limit} loaded",
        record.len(), record.iter().map(|(model, usage)| format!("{model} {:.1}", usage.score_at(now)))
            .collect::<Vec<_>>().join(", ")));
    let started = Instant::now();
    let mut count = 0;
    for (rank, (model, _)) in record.iter().enumerate() {
        let Some(slot) = slot(model) else { break };
        if slot.model.try_lock().map(|loaded| loaded.is_some()).unwrap_or(true) {
            continue;
        }
        // Quiet first: nothing spoken or loading for a line, for a moment.
        while SPEAKING.load(Ordering::Relaxed) > 0 || LOADING.load(Ordering::Relaxed) > 0
            || since_start_ms().saturating_sub(LAST_LINE.load(Ordering::Relaxed)) < QUIET_MS {
            idle(Duration::from_millis(250), &mut saved);
        }
        if slots().lock().map(|map| loaded_count(&map)).unwrap_or(limit) >= limit {
            log::write(&format!("loading ahead stops: {limit} model(s) loaded, the limit"));
            break;
        }
        // Loaded already, or a line loading it: nothing to do.
        let Ok(mut cell) = slot.model.try_lock() else { continue };
        if cell.is_some() {
            continue;
        }
        // Below every line's tick (the less used, the lower), unless a line asked for it before.
        slot.used.fetch_max(AHEAD_TICKS - 1 - rank as u64, Ordering::Relaxed);
        let made = create_model(model, true);
        let ok = made.is_some();
        *cell = made;
        drop(cell);
        if ok {
            count += 1;
            // A line loading another meanwhile may have filled the last place: the model asked for
            // longest ago goes, which is a model loaded ahead before any a line asked for.
            make_room("");
        }
        idle(BETWEEN, &mut saved);
    }
    log::write(&format!("loading ahead done: {count} model(s) in {:?}", started.elapsed()));
    loop {
        idle(SAVE_EVERY, &mut saved);
    }
}

// ---- Speaking ----

/// Where a line's audio goes: a C function and its context (the extension's queue for the line).
/// It gets mono float samples at OUTPUT_RATE, or none at all to ask whether to go on; it answers
/// false to stop (the line was cancelled).
#[derive(Clone, Copy)]
pub struct Sink {
    pub write: extern "C" fn(context: *mut c_void, samples: *const f32, count: usize) -> bool,
    pub context: *mut c_void,
}

impl Sink {
    fn write(&self, samples: &[f32]) -> bool {
        (self.write)(self.context, samples.as_ptr(), samples.len())
    }

    fn stopped(&self) -> bool {
        !(self.write)(self.context, std::ptr::null(), 0)
    }
}

struct Voice {
    model: Arc<Model>,
    id: String,
    name: String,
    speaker: i32,
}

/// A speaker code at the start of the text, `{sp:3}`: the model's speaker to say it with. Taken out
/// of the text either way; a speaker the model does not have is ignored (as on Windows).
fn take_speaker(parts: &mut Vec<Part>, speakers: i32) -> Option<i32> {
    let index = parts.iter().position(|part| matches!(part, Part::Say(run) if !run.text.trim().is_empty()))?;
    let Part::Say(run) = &mut parts[index] else { return None };
    let text = run.text.trim_start();
    let rest = text.strip_prefix("{sp:")?;
    let end = rest.find('}')?;
    let speaker = rest[..end].parse::<i32>().ok();
    run.text = rest[end + 1..].trim_start().to_string();
    if run.text.is_empty() {
        parts.remove(index);
    }
    speaker.filter(|s| (0..speakers).contains(s))
}

// ---- Who says a line the game hides from the addon (as on Windows; DOCS.md) ----

#[derive(Clone, Debug, PartialEq)]
struct Member {
    voice: String,
    speaker: i32,
    pitch: i32,
    volume: u32,
    muted: bool,
}

#[derive(Default)]
struct Group {
    serial: String,
    pending: HashMap<String, Member>,
    members: HashMap<String, Member>,
}

fn group() -> &'static Mutex<Group> {
    static GROUP: OnceLock<Mutex<Group>> = OnceLock::new();
    GROUP.get_or_init(|| Mutex::new(Group::default()))
}

/// Takes a group map's part, `spmap:<serial>:<part>:<count>:<entries>`, each entry
/// `<name>=<voice>,<speaker>,<pitch>,<volume>,<muted 0|1>` and separated by `;`. The last part
/// replaces the group. True for any map part (the line is then not spoken).
fn take_group(mark: &str) -> bool {
    let Some(rest) = mark.strip_prefix("spmap:") else { return false };
    let mut fields = rest.splitn(4, ':');
    let (Some(serial), Some(part), Some(count), Some(entries)) = (fields.next(), fields.next(), fields.next(), fields.next())
    else { return true };
    let (Ok(part), Ok(count)) = (part.parse::<u32>(), count.parse::<u32>()) else { return true };
    let Ok(mut group) = group().lock() else { return true };
    if part <= 1 || group.serial != serial {
        group.serial = serial.to_string();
        group.pending.clear();
    }
    for entry in entries.split(';') {
        let Some((name, about)) = entry.split_once('=') else { continue };
        let fields: Vec<&str> = about.split(',').collect();
        if fields.len() < 5 || name.trim().is_empty() {
            continue;
        }
        group.pending.insert(name.trim().to_lowercase(), Member {
            voice: fields[0].trim().to_string(),
            speaker: fields[1].trim().parse().unwrap_or(0),
            pitch: fields[2].trim().parse::<i32>().unwrap_or(0).clamp(-6, 6),
            volume: fields[3].trim().parse::<u32>().unwrap_or(100).min(100),
            muted: fields[4].trim() == "1",
        });
    }
    if part >= count {
        group.members = std::mem::take(&mut group.pending);
        log::write(&format!("group map {serial}: {} member(s)", group.members.len()));
    }
    true
}

/// The member a hidden line's sender is: by their full name ("Name-Realm"), else by the name alone
/// when only one member has it.
fn member(name: &str) -> Option<Member> {
    let group = group().lock().ok()?;
    let name = name.trim().to_lowercase();
    if let Some(member) = group.members.get(&name) {
        return Some(member.clone());
    }
    let short = name.split('-').next().unwrap_or(&name);
    let mut alike = group.members.iter().filter(|(key, _)| key.split('-').next() == Some(short));
    let (_, member) = alike.next()?;
    if alike.next().is_some() {
        return None;
    }
    Some(member.clone())
}

/// `samples` played `factor` times as fast (linear interpolation): higher by that factor, and
/// shorter; the caller made them that much slower to begin with (as on Windows).
fn resample(samples: &[f32], factor: f32) -> Vec<f32> {
    if (factor - 1.0).abs() < 1e-3 || samples.len() < 2 {
        return samples.to_vec();
    }
    let length = (samples.len() as f32 / factor) as usize;
    (0..length)
        .map(|i| {
            let position = i as f32 * factor;
            let index = (position as usize).min(samples.len() - 1);
            let next = (index + 1).min(samples.len() - 1);
            let weight = position - index as f32;
            samples[index] * (1.0 - weight) + samples[next] * weight
        })
        .collect()
}

/// The utterance's own rate as SAPI's steps (-10 to 10), from the prosody's factor. WoW hands its
/// speech rate `r` to AVSpeechUtterance as 0.5 + r/20 (measured: 1 arrives as "130%"), and macOS
/// writes a rate u above its default 0.5 as 100 + (u - 0.5) * 600 percent, one below as u * 200.
fn utterance_steps(factor: f32) -> f32 {
    if factor >= 1.0 { (factor - 1.0) * 100.0 / 30.0 } else { (factor - 1.0) * 10.0 }
}

/// What a run is said with: speed (SAPI's: a third to three times as fast, -10 to 10, the
/// utterance's own rate added in the same steps), the pitch shift in semitones (a few at most), and
/// the gain.
fn shape(run: &Run) -> (f32, f32, f32) {
    let level = &run.level;
    let rate = (utterance_steps(level.speed) + level.rate as f32).clamp(-10.0, 10.0);
    let speed = 3f32.powf(rate / 10.0).clamp(0.4, 2.5);
    let semitones = (level.pitch as f32 + level.semitones).clamp(-6.0, 6.0);
    let gain = level.gain * (level.volume.min(100) as f32 / 100.0);
    (speed, semitones, gain)
}

/// Says `ssml` with the voice of model `model`, writing the audio to `sink`. False when that voice
/// could not be loaded.
pub fn speak(model: &str, ssml: &str, sink: Sink) -> bool {
    let _speaking = Counted::new(&SPEAKING);
    LAST_LINE.store(since_start_ms(), Ordering::Relaxed);
    let spoken = speak_line(model, ssml, sink);
    LAST_LINE.store(since_start_ms(), Ordering::Relaxed);
    spoken
}

fn speak_line(model: &str, ssml: &str, sink: Sink) -> bool {
    let Some(loaded) = load_model(model) else {
        log::write(&format!("no voice {model:?} to speak with"));
        return false;
    };
    let name = voice_name(model).map(|(name, _)| name).unwrap_or_else(|| model.to_string());
    let mut voice = Voice { model: loaded, id: model.to_string(), name, speaker: 0 };
    let mut parts = markup::parse(ssml);
    if log::enabled() {
        log::write(&format!("{}: {ssml:?}", voice.name));
    }
    if let Some(speaker) = take_speaker(&mut parts, voice.model.speakers) {
        voice.speaker = speaker;
    }
    // The addon's group map: kept, not said.
    if parts.iter().any(|part| matches!(part, Part::Mark(mark) if take_group(mark))) {
        return true;
    }
    // A line whose sender the game hid from the addon: in that member's voice.
    let who = parts.iter().find_map(|part| match part {
        Part::Mark(mark) => mark.strip_prefix("spwho:").map(str::to_string),
        _ => None,
    });
    if let Some(who) = who {
        match member(&who) {
            Some(member) if member.muted => return true,
            Some(member) => {
                if !member.voice.eq_ignore_ascii_case(&voice.name) {
                    let routed = model_named(&member.voice).and_then(|id| {
                        let loaded = load_model(&id)?;
                        Some(Voice { model: loaded, id, speaker: 0, name: member.voice.clone() })
                    });
                    match routed {
                        Some(routed) => voice = routed,
                        None => log::write(&format!("no installed voice named {:?}", member.voice)),
                    }
                }
                if (0..voice.model.speakers).contains(&member.speaker) {
                    voice.speaker = member.speaker;
                }
                for part in parts.iter_mut() {
                    if let Part::Say(run) = part {
                        run.level.pitch += member.pitch;
                        run.level.volume = run.level.volume * member.volume / 100;
                    }
                }
            }
            None => {
                if log::enabled() {
                    log::write("a hidden line's sender is not in the group map");
                }
            }
        }
    }
    // A line heard, for the usage record, and the game's first starts loading ahead; not the addon's
    // warm-up lines, which it says at volume 0, nor a check's (the app's, Test-Voice's on Windows),
    // which carries the bookmark `sptest` (on Windows the game's exe tells them apart).
    let checking = parts.iter().any(|part| matches!(part, Part::Mark(mark) if mark == "sptest"));
    if !checking {
        start_preloader();
        if parts.iter().any(|part| matches!(part, Part::Say(run)
            if !run.text.trim().is_empty() && run.level.gain > 0.0 && run.level.volume > 0))
        {
            note_use(&voice.id);
        }
    }
    for part in parts {
        if sink.stopped() {
            return true;
        }
        match part {
            Part::Silence(ms) => {
                let count = (OUTPUT_RATE as u64 * ms as u64 / 1000) as usize;
                if !sink.write(&vec![0.0; count]) {
                    return true;
                }
            }
            Part::Say(run) => {
                if !say(&voice, &run, sink) {
                    return true;
                }
            }
            Part::Mark(_) => {}
        }
    }
    true
}

/// One run, sentence by sentence. False when it was stopped.
fn say(voice: &Voice, run: &Run, sink: Sink) -> bool {
    if run.text.trim().is_empty() {
        return true;
    }
    let (speed, semitones, gain) = shape(run);
    let shift = 2f32.powf(semitones / 12.0);
    // Made `shift` times slower, then played `shift` times as fast: as long, and higher by `shift`.
    // A model at another rate than the output's is resampled to it on the way.
    let factor = shift * voice.model.sample_rate as f32 / OUTPUT_RATE as f32;
    let config = GenerationConfig { speed: speed / shift, sid: voice.speaker, ..Default::default() };
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let callback_stopped = stopped.clone();
    let callback = move |chunk: &[f32], _progress: f32| -> bool {
        let samples: Vec<f32> = resample(chunk, factor).iter().map(|s| (s * gain).clamp(-1.0, 1.0)).collect();
        if !sink.write(&samples) {
            callback_stopped.store(true, Ordering::Relaxed);
            return false;
        }
        true
    };
    let started = Instant::now();
    let _turn = voice.model.busy.lock();
    let audio = voice.model.tts.generate_with_config(&run.text, &config, Some(callback));
    if audio.is_none() {
        log::write(&format!("{}: nothing made for {:?}", voice.name, run.text));
    } else if log::enabled() {
        log::write(&format!("{} ({}, speaker {}): {:?} in {:?} (speed {speed:.2}, shift {semitones:.1}, gain {gain:.2})",
            voice.name, voice.id, voice.speaker, run.text, started.elapsed()));
    }
    !stopped.load(Ordering::Relaxed)
}

// ---- The C functions (include/spoken_voice.h) ----

unsafe fn text<'a>(pointer: *const c_char) -> Option<&'a str> {
    if pointer.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(pointer) }.to_str().ok()
}

/// Sets where the voices are (`root`: its `voices` and `espeak-ng-data` folders), the log's folder
/// (may be null: no log) and the Mac's RAM in MB. Only the first call counts.
///
/// # Safety
/// `root` and `log_dir` are null or NUL-terminated UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spv_init(root: *const c_char, log_dir: *const c_char, ram_mb: u64) {
    let _ = std::panic::catch_unwind(|| {
        let Some(root) = (unsafe { text(root) }) else { return };
        let log_dir = unsafe { text(log_dir) }.map(Path::new);
        init(Path::new(root), log_dir, ram_mb);
    });
}

/// The voices installed, one a line: `<model>\t<name>\t<1 male|2 female>\n`. Writes them to
/// `buffer` (NUL-terminated) when it holds more than the returned length, which it always returns.
///
/// # Safety
/// `buffer` is null or `size` bytes long.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spv_voices(buffer: *mut c_char, size: usize) -> usize {
    std::panic::catch_unwind(|| {
        let list: String = installed()
            .iter()
            .map(|v| format!("{}\t{}\t{}\n", v.model, v.name, v.gender as i32))
            .collect();
        if !buffer.is_null() && size > list.len() {
            unsafe {
                std::ptr::copy_nonoverlapping(list.as_ptr(), buffer as *mut u8, list.len());
                *buffer.add(list.len()) = 0;
            }
        }
        list.len()
    })
    .unwrap_or(0)
}

/// Says `ssml` (the SSML of an AVSpeechSynthesisProviderRequest) with the voice of model `model`,
/// the audio to `write(context, samples, count)` as it is made, on this thread. 0 when spoken (or
/// stopped, or a line that is not said), 1 when that voice could not be loaded, 2 for bad arguments,
/// 3 when the engine failed.
///
/// # Safety
/// `model` and `ssml` are NUL-terminated; `write` may be called with `context` until this returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spv_speak(model: *const c_char, ssml: *const c_char,
    write: extern "C" fn(*mut c_void, *const f32, usize) -> bool, context: *mut c_void) -> i32 {
    let sink = Sink { write, context };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let (Some(model), Some(ssml)) = (unsafe { text(model) }, unsafe { text(ssml) }) else { return 2 };
        if speak(model, ssml, sink) { 0 } else { 1 }
    }))
    .unwrap_or_else(|_| {
        log::write("the engine failed (a panic) while speaking");
        3
    })
}

/// Loads model `model` now, if it is not loaded yet (for a line soon). True when it is loaded.
///
/// # Safety
/// `model` is NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spv_load(model: *const c_char) -> bool {
    std::panic::catch_unwind(|| unsafe { text(model) }.and_then(load_model).is_some()).unwrap_or(false)
}

/// The rate of the audio spv_speak writes: 22,050 Hz.
#[unsafe(no_mangle)]
pub extern "C" fn spv_sample_rate() -> u32 {
    OUTPUT_RATE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_names_as_windows() {
        assert_eq!(voice_name("orc_male"), Some(("Spoken Players Orc Male".into(), Gender::Male)));
        assert_eq!(voice_name("nightelf_female"), Some(("Spoken Players Night Elf Female".into(), Gender::Female)));
        assert_eq!(voice_name("kultiran_male"), Some(("Spoken Players Kul Tiran Male".into(), Gender::Male)));
        assert_eq!(voice_name("dwarf_male_quests"), Some(("Spoken Players Dwarf Male Quests".into(), Gender::Male)));
        assert_eq!(voice_name("dwarf_male_old_guard"), Some(("Spoken Players Dwarf Male Old Guard".into(), Gender::Male)));
        assert_eq!(voice_name("leaders"), Some(("Spoken Players Leader Voices".into(), Gender::Male)));
        assert_eq!(voice_name("murloc"), Some(("Spoken Players Murlocs".into(), Gender::Male)));
        assert_eq!(voice_name("elf_male"), None);
        assert_eq!(voice_name("orc_other"), None);
        assert_eq!(voice_name("orc"), None);
    }

    #[test]
    fn every_published_model_has_a_voice() {
        let info = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/dist/voices-info");
        let mut count = 0;
        for entry in std::fs::read_dir(info).unwrap().flatten() {
            let model = entry.file_name().into_string().unwrap();
            assert!(voice_name(&model).is_some(), "{model}");
            count += 1;
        }
        assert!(count >= 48);
    }

    #[test]
    fn speaker_code() {
        let mut parts = markup::parse("<speak>{sp:3}<unknown middle=\"2\">Hi</unknown></speak>");
        assert_eq!(take_speaker(&mut parts, 8), Some(3));
        assert_eq!(parts.len(), 1);
        let mut parts = markup::parse("<speak>  {sp:12} Hello</speak>");
        assert_eq!(take_speaker(&mut parts, 8), None);
        assert!(matches!(&parts[0], Part::Say(run) if run.text == "Hello"));
        let mut parts = markup::parse("<speak>Hello {sp:1}</speak>");
        assert_eq!(take_speaker(&mut parts, 8), None);
    }

    #[test]
    fn group_map_and_hidden_senders() {
        assert!(take_group("spmap:7:1:2:Thrall-Mal'Ganis=Spoken Players Orc Male,4,2,80,0;"));
        assert!(member("Thrall-Mal'Ganis").is_none(), "not until the last part");
        assert!(take_group("spmap:7:2:2:Jaina-Proudmoore=Spoken Players Human Female,1,-9,150,0;Bob-A=x,0,0,100,1;Bob-B=y,0,0,100,0"));
        let thrall = member("thrall-mal'ganis").unwrap();
        assert_eq!(thrall, Member { voice: "Spoken Players Orc Male".into(), speaker: 4, pitch: 2, volume: 80, muted: false });
        let jaina = member("Jaina").unwrap();
        assert_eq!((jaina.pitch, jaina.volume), (-6, 100));
        assert!(member("Bob").is_none(), "two Bobs");
        assert!(member("Bob-A").unwrap().muted);
        assert!(!take_group("spwho:Thrall"));
    }

    #[test]
    fn shaping() {
        let run = |rate, pitch, speed: f32| Run {
            text: "x".into(),
            level: markup::Level { rate, pitch, speed, ..Default::default() },
        };
        let (speed, semitones, gain) = shape(&run(0, 0, 1.0));
        assert!((speed - 1.0).abs() < 1e-6 && semitones == 0.0 && gain == 1.0);
        // WoW's rate 1 arrives as 130%: as fast as SAPI's rate 1 on Windows.
        let (speed, ..) = shape(&run(0, 0, 1.3));
        assert!((speed - 3f32.powf(0.1)).abs() < 1e-4, "{speed}");
        // WoW's ends: 400% is +10, 0% is -10; with a tag's -10 back to 1.
        let (speed, ..) = shape(&run(-10, 0, 4.0));
        assert!((speed - 1.0).abs() < 1e-4, "{speed}");
        let (speed, ..) = shape(&run(0, 0, 0.0));
        assert!((speed - 0.4).abs() < 1e-4, "{speed}");
        let (speed, semitones, _) = shape(&run(10, 9, 4.0));
        assert_eq!((speed, semitones), (2.5, 6.0));
    }

    #[test]
    fn usage_record() {
        let record = parse_usage("# header\n2.500\t7\t1000\torc_male\nbad line\n-1\t1\t1\tx\n1\t1\t1\t\n");
        assert_eq!(record.len(), 1);
        let orc = record["orc_male"];
        assert_eq!(orc, Usage { score: 2.5, lines: 7, last: 1000 });
        let week = 7 * 86400;
        assert!((orc.score_at(1000 + week) - 1.25).abs() < 1e-9);
        assert_eq!(orc.score_at(0), 2.5);
    }

    #[test]
    fn resampling() {
        let samples: Vec<f32> = (0..100).map(|i| i as f32).collect();
        assert_eq!(resample(&samples, 1.0), samples);
        let faster = resample(&samples, 2.0);
        assert_eq!(faster.len(), 50);
        assert_eq!(faster[10], 20.0);
        let slower = resample(&samples, 0.5);
        assert_eq!(slower.len(), 200);
        assert_eq!(slower[3], 1.5);
    }
}
