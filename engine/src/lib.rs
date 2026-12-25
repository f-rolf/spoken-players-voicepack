//! Spoken Voice: a Windows speech (SAPI 5) engine that speaks with small Piper models, so WoW's
//! text to speech (C_VoiceChat.SpeakText) can use them like any installed voice.
//!
//! Each voice is a SAPI voice token in the registry whose CLSID is this engine's and which names
//! its model folder (`ModelDir`: model.onnx, tokens.txt), espeak-ng's data (`DataDir`) and, for a
//! model with several speakers, the speaker (`SpeakerId`). Models are loaded once per process and
//! shared by every utterance that uses them; speech is written sentence by sentence as it is made.
//!
//! In the game, the engine also keeps a record of which models spoke, how often and how lately
//! (`usage.txt` beside its log), and a minute after it was loaded, loads the most used of them ahead
//! on a thread of its own: one at a time, at low priority, only while no line is being spoken, and
//! only into room the model limit leaves free. A line whose model is not loaded still loads it at
//! once, ahead of that thread.
//!
//! Model loads and anything that went wrong are always logged. With the log's `verbose` switch on,
//! every call the program makes into the engine is too, with how long it took, on which thread, and
//! from where (the modules on the calling thread's stack, as module+offset): what the engine is asked
//! to do while a game loads, and how long it holds it up.

mod lang;
mod log;

use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sherpa_onnx::{GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig, OfflineTtsVitsModelConfig};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_POINTER, HMODULE, S_FALSE};
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, OpenProcessToken, OpenThread,
    SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_NORMAL, THREAD_SET_INFORMATION};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement, w};

/// This DLL, set when it is loaded: its frames are left out of the callers logged.
static MODULE: AtomicUsize = AtomicUsize::new(0);
static FACTORIES: AtomicU32 = AtomicU32::new(0);
static INSTANCES: AtomicU32 = AtomicU32::new(0);
static TOKENS: AtomicU32 = AtomicU32::new(0);

/// Who called: the modules on this thread's stack outside the engine, nearest first, as
/// module+offset (Wow.exe+0x1a2b3c < sapi.dll+0x4d5e). Only addresses, read from the engine's own
/// call; nothing of the program's is changed.
fn caller() -> String {
    let mut frames = [std::ptr::null_mut(); 32];
    let count = unsafe { RtlCaptureStackBackTrace(1, &mut frames, None) } as usize;
    let ours = MODULE.load(Ordering::Relaxed);
    let mut chain: Vec<String> = Vec::new();
    for &address in &frames[..count] {
        let mut module = HMODULE::default();
        // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT
        if unsafe { GetModuleHandleExW(4 | 2, PCWSTR(address as *const u16), &mut module) }.is_err() {
            chain.push(format!("{address:p}"));
            continue;
        }
        if module.0 as usize == ours {
            continue;
        }
        let mut name = [0u16; 260];
        let length = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
        let path = String::from_utf16_lossy(&name[..length]);
        let file = path.rsplit('\\').next().unwrap_or(&path).to_string();
        chain.push(format!("{file}+{:#x}", address as usize - module.0 as usize));
        if chain.len() >= 10 {
            break;
        }
    }
    chain.join(" < ")
}

/// The program's memory: what it has in RAM and what it has committed, in MB.
fn memory() -> String {
    let mut counters = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    match unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) } {
        Ok(()) => format!("{} MB in RAM, {} MB committed", counters.WorkingSetSize >> 20, counters.PagefileUsage >> 20),
        Err(_) => "memory unknown".into(),
    }
}

/// The program's integrity level (low means sandboxed: it may write to AppData\LocalLow only).
fn integrity() -> String {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return "unknown".into();
        }
        let mut buffer = [0u8; 256];
        let mut length = 0u32;
        let read = GetTokenInformation(token, TokenIntegrityLevel, Some(buffer.as_mut_ptr() as *mut c_void),
            buffer.len() as u32, &mut length);
        let _ = CloseHandle(token);
        if read.is_err() {
            return "unknown".into();
        }
        let label = &*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let count = *GetSidSubAuthorityCount(label.Label.Sid) as u32;
        let level = *GetSidSubAuthority(label.Label.Sid, count.saturating_sub(1));
        let name = match level {
            0..=0x0fff => "untrusted",
            0x1000..=0x1fff => "low",
            0x2000..=0x2fff => "medium",
            0x3000..=0x3fff => "high",
            _ => "system",
        };
        format!("{name} ({level:#x})")
    }
}

/// Logs, once, which program loaded the engine: the first sign it is in use there at all.
fn announce() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        log::write(&format!("engine loaded into {exe} ({:?} before its first use; {}; integrity {}; log in {:?})",
            log::start().elapsed(), memory(), integrity(), log::folder()));
        start_preloader();
    });
}

/// This engine's class: the CLSID the voice tokens name.
pub const CLSID_SPOKEN_VOICE: GUID = GUID::from_u128(0x055bf9e8_68b3_4cb2_8090_50895f4bcc68);
/// SAPI's format ID for "a WAVEFORMATEX follows" (SPDFID_WaveFormatEx).
const SPDFID_WAVEFORMATEX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
const DEFAULT_RATE: u32 = 22050;

/// A loaded model, shared by every engine instance (every SpVoice) that speaks with it. One
/// utterance at a time per model: each takes a fraction of its length to make, so lines that
/// overlap in the game only wait a moment for each other. Up to max_models of them stay loaded.
struct Model {
    tts: OfflineTts,
    sample_rate: u32,
    speakers: i32,
    busy: Mutex<()>,
}

/// A speaker code at the start of the text, `{sp:3}`: the model's speaker to say it with, in place of
/// the token's. The voicepack registers one voice per model (WoW looks at every installed voice
/// several times over for each one while it loads, so a voice per speaker held it up for half a
/// minute); the addon picks the speaker this way. Taken out of the text either way; a speaker the
/// model does not have is ignored.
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

// ---- Who says a line the game hides from the addon ----
//
// In a boss fight WoW hides each chat line's text and sender from addons (its chat messaging
// lockdown); the addon can still join the hidden sender's name and text and hand them to a voice,
// and they reach the engine as plain text. So the addon tells the engine, ahead of time and in
// silent lines, which voice each group member speaks with (`spmap:` bookmarks), and in the fight
// puts the hidden sender's name in a bookmark before the text (`spwho:`): the engine says the line
// in that member's voice. Engines from before this ignore bookmarks and say the text in the
// voice it was sent to.

/// A group member as the addon described them: their voice (the token's name, "Spoken Players Orc
/// Male"), its speaker, a pitch step in semitones, a volume (%, at most 100), or muted.
#[derive(Clone)]
struct Member {
    voice: String,
    speaker: i32,
    pitch: i32,
    volume: u32,
    muted: bool,
}

/// The group the addon last described (`members`, by name in lower case: "name-realm"), and one
/// being described over several lines (`pending`, of the map `serial`).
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
/// when only one member has it (chat may leave the realm off, the map may not).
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

/// A voice's model folder and espeak data, by the voice's name, from the machine's voice tokens
/// (HKLM\SOFTWARE\Microsoft\Speech\Voices\Tokens\*: the name as the default value, ModelDir and
/// DataDir); looked up once per name.
fn voice_dirs(name: &str) -> Option<(String, String)> {
    static FOUND: OnceLock<Mutex<HashMap<String, Option<(String, String)>>>> = OnceLock::new();
    let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(dirs) = found.lock().ok()?.get(name) {
        return dirs.clone();
    }
    let dirs = find_voice(name);
    if dirs.is_none() {
        log::write(&format!("no voice token named {name:?}"));
    }
    found.lock().ok()?.insert(name.to_string(), dirs.clone());
    dirs
}

fn registry_string(key: HKEY, subkey: &str, value: Option<&str>) -> Option<String> {
    let subkey: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    let value: Option<Vec<u16>> = value.map(|v| v.encode_utf16().chain(Some(0)).collect());
    let value_ptr = value.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let mut buffer = [0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    let read = unsafe {
        RegGetValueW(key, PCWSTR(subkey.as_ptr()), value_ptr, RRF_RT_REG_SZ, None,
            Some(buffer.as_mut_ptr() as *mut c_void), Some(&mut size))
    };
    if read.is_err() {
        return None;
    }
    let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..length]).trim_end_matches('\0').to_string())
}

fn find_voice(name: &str) -> Option<(String, String)> {
    let mut tokens = HKEY::default();
    let opened = unsafe {
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Microsoft\\Speech\\Voices\\Tokens"), None, KEY_READ, &mut tokens)
    };
    if opened.is_err() {
        return None;
    }
    let mut result = None;
    for index in 0.. {
        let mut buffer = [0u16; 256];
        let mut length = buffer.len() as u32;
        let listed = unsafe {
            RegEnumKeyExW(tokens, index, Some(PWSTR(buffer.as_mut_ptr())), &mut length, None, None, None, None)
        };
        if listed.is_err() {
            break;
        }
        let key = String::from_utf16_lossy(&buffer[..length as usize]);
        if registry_string(tokens, &key, None).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            result = registry_string(tokens, &key, Some("ModelDir")).zip(registry_string(tokens, &key, Some("DataDir")));
            break;
        }
    }
    unsafe {
        let _ = RegCloseKey(tokens);
    }
    result
}

// ---- Spanish ----
//
// A model may have a Spanish twin: the same speakers, trained on the Spanish game's voices, in a
// folder of the same name with ".es" after it (`voices\orc_male.es` beside `voices\orc_male`). The
// setup installs them only when asked for, and registers no voice for them: every voice WoW lists
// costs every player load time (a WoW bug), so the Spanish voices are the same voices, speaking
// Spanish where a line is (lang.rs). A model without a twin (a race no one trained in Spanish yet,
// the leaders) speaks a Spanish line with a stand-in's: its kin's, else another of the same body
// type; the murlocs keep their own.

/// For a model with no Spanish twin, the races whose Spanish voices stand in for it (folder names):
/// the first one installed (the Skyborne are WoW Forever's: a retail install has none).
const STAND_INS: &[(&str, &[&str])] = &[
    ("bloodelf", &["skyborne", "nightelf"]), ("darkiron", &["dwarf"]), ("dracthyr", &["human"]),
    ("draenei", &["human"]), ("earthen", &["dwarf"]), ("goblin", &["gnome"]), ("kultiran", &["human"]),
    ("mechagnome", &["gnome"]), ("nightborne", &["nightelf"]), ("pandaren", &["dwarf"]),
    ("voidelf", &["skyborne", "nightelf"]), ("vulpera", &["gnome"]), ("worgen", &["human"]),
    ("zandalari", &["troll"]),
];

/// For the leaders' model, by speaker: the race and body type whose Spanish voices stand in.
const LEADER_STAND_INS: &[(&str, &str)] = &[
    ("alexstrasza", "human_female"), ("deathwing", "orc_male"), ("garrosh", "orc_male"),
    ("guldan", "orc_male"), ("illidan", "nightelf_male"), ("kelthuzad", "undead_male"),
    ("kiljaeden", "orc_male"), ("lichking", "undead_male"), ("medivh", "human_male"),
    ("nzoth", "undead_male"), ("sylvanas", "undead_female"), ("tirion", "human_male"),
    ("varian", "human_male"),
];

/// The strings of a list in a voice.json (`"speakers": ["player", ...]`). Its keys are unique in
/// that file and its names plain, so a plain search does; no JSON parser for one list.
fn json_list(info: &str, key: &str) -> Vec<String> {
    let Some(at) = info.find(&format!("\"{key}\"")) else { return Vec::new() };
    let rest = &info[at + key.len() + 2..];
    let (Some(open), Some(close)) = (rest.find('['), rest.find(']')) else { return Vec::new() };
    if close < open {
        return Vec::new();
    }
    rest[open + 1..close].split(',').map(|item| item.trim().trim_matches('"').to_string())
        .filter(|item| !item.is_empty()).collect()
}

/// A model folder's speakers by name, in the engine's order (its voice.json's); looked up once.
fn speakers_of(model_dir: &str) -> Vec<String> {
    static FOUND: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(names) = found.lock().ok().and_then(|f| f.get(model_dir).cloned()) {
        return names;
    }
    let info = std::fs::read_to_string(format!("{model_dir}\\voice.json")).unwrap_or_default();
    let names = json_list(&info, "speakers");
    if let Ok(mut found) = found.lock() {
        found.insert(model_dir.to_string(), names.clone());
    }
    names
}

/// The speaker of the model in `dir` who says what speaker `name` of another model would: the same
/// one where it has them ("player", "thrall"), a player voice as its player ("draenei_player"), else
/// one of its everyday voices (its player and Spoken's own), the same for that name every time.
fn speaker_in(dir: &str, name: &str) -> Option<i32> {
    let speakers = speakers_of(dir);
    if speakers.is_empty() {
        return None;
    }
    if let Some(at) = speakers.iter().position(|s| s == name) {
        return Some(at as i32);
    }
    // A player voice ("draenei_player", "lightforged_player") as the player.
    if name.ends_with("_player") {
        if let Some(at) = speakers.iter().position(|s| s == "player") {
            return Some(at as i32);
        }
    }
    let everyday: Vec<usize> = (0..speakers.len())
        .filter(|&i| speakers[i] == "player" || speakers[i].starts_with("spoken_")).collect();
    let pool = if everyday.is_empty() { (0..speakers.len()).collect() } else { everyday };
    let hash = name.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    Some(pool[hash as usize % pool.len()] as i32)
}

/// The Spanish voice for speaker `speaker` of the model in `model_dir`: its twin's same speaker,
/// else a stand-in's (STAND_INS, LEADER_STAND_INS); the folder and the speaker. None where no
/// Spanish voice is installed for it. Looked up once per model and speaker.
fn spanish_voice(model_dir: &str, speaker: i32) -> Option<(String, i32)> {
    static FOUND: OnceLock<Mutex<HashMap<(String, i32), Option<(String, i32)>>>> = OnceLock::new();
    let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (model_dir.to_string(), speaker);
    if let Some(known) = found.lock().ok().and_then(|f| f.get(&key).cloned()) {
        return known;
    }
    let installed = |dir: &str| Path::new(dir).join("model.onnx").is_file();
    let name = speakers_of(model_dir).get(speaker.max(0) as usize).cloned().unwrap_or_else(|| speaker.to_string());
    let dir = Path::new(model_dir);
    let folder = dir.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    let twin = format!("{model_dir}.es");
    let result = if installed(&twin) {
        speaker_in(&twin, &name).map(|s| (twin, s))
    } else {
        let stand_ins: Vec<String> = if folder == "leaders" {
            LEADER_STAND_INS.iter().filter(|(leader, _)| *leader == name).map(|(_, to)| to.to_string()).collect()
        } else {
            folder.rsplit_once('_').and_then(|(race, body)| {
                let (_, kin) = STAND_INS.iter().find(|(from, _)| *from == race)?;
                Some(kin.iter().map(|to| format!("{to}_{body}")).collect())
            }).unwrap_or_default()
        };
        stand_ins.iter()
            .filter_map(|to| Some(dir.parent()?.join(format!("{to}.es")).to_string_lossy().into_owned()))
            .find(|to| installed(to))
            .and_then(|to| speaker_in(&to, &name).map(|s| (to, s)))
    };
    if log::enabled() {
        log::write(&format!("Spanish voice for {folder} {name}: {result:?}"));
    }
    if let Ok(mut found) = found.lock() {
        found.insert(key, result.clone());
    }
    result
}

/// A bookmark of the addon's (`splang:`, `spsay:es:`, `splid:`), its text.
fn mark_text<'a>(parts: &'a [Part], prefix: &str) -> Option<&'a str> {
    parts.iter().find_map(|part| match part {
        Part::Mark(mark) => mark.strip_prefix(prefix),
        _ => None,
    })
}

/// A line's runs as the Spanish voice says them: the addon's Spanish wording of the line
/// (`spsay:es:`, its own Spanish replacements done: said as it is) in place of its text where it sent
/// one (an empty one: the text as it is, the wording being the same), else the text with shorthand
/// written out the Spanish way (lang.rs).
fn spanish_parts(parts: Vec<Part>, alt: Option<&str>) -> Vec<Part> {
    if alt == Some("") {
        return parts;
    }
    let mut out = Vec::with_capacity(parts.len());
    let mut placed = false;
    for part in parts {
        match part {
            Part::Say(mut run) => {
                match alt {
                    Some(_) if placed => continue,
                    Some(alt) => {
                        run.text = alt.to_string();
                        placed = true;
                    }
                    None => run.text = lang::spanish_text(&run.text),
                }
                out.push(Part::Say(run));
            }
            other => out.push(other),
        }
    }
    out
}

/// One model's place in the cache: the model once loaded (None before, or after it was unloaded to
/// make room), and when it was last asked for. Each model loads under its own lock, so a model being
/// loaded holds up only the lines waiting for that model, never a line of one already loaded.
struct Slot {
    model: Mutex<Option<Arc<Model>>>,
    used: AtomicU64,
    /// Being loaded by the preloader (whose thread a line waiting for it hurries along).
    ahead: AtomicBool,
}

fn slots() -> &'static Mutex<HashMap<String, Arc<Slot>>> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Arc<Slot>>>> = OnceLock::new();
    SLOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn slot(key: &str) -> Option<Arc<Slot>> {
    Some(slots().lock().ok()?.entry(key.to_string())
        .or_insert_with(|| Arc::new(Slot { model: Mutex::new(None), used: AtomicU64::new(0), ahead: AtomicBool::new(false) }))
        .clone())
}

/// Ticks for "last asked for": a count, not a time. Lines' ticks start above AHEAD_TICKS; a model
/// loaded ahead and not asked for since stays below, so it is the first to make room.
static CLOCK: AtomicU64 = AtomicU64::new(AHEAD_TICKS);
const AHEAD_TICKS: u64 = 1 << 16;

/// Models loaded, counting one being loaded.
fn loaded_count(map: &HashMap<String, Arc<Slot>>) -> usize {
    map.values().filter(|slot| slot.model.try_lock().map(|model| model.is_some()).unwrap_or(true)).count()
}

/// What a loaded model takes in RAM, about: 74 MB of weights and onnxruntime's graph and buffers
/// around them (measured 2026-10-25: 101 to 127 MB each, 48 models).
const MODEL_MB: u64 = 110;

/// How many models stay loaded at once: as many as fit in a tenth of the PC's RAM (8 GB: 7, 16 GB:
/// 14, 32 GB: 29, so about 0.8, 1.5 and 3.2 GB), at least 2. Past that, the one asked for longest ago
/// is unloaded. `MaxModels` (DWORD) under HKLM\SOFTWARE\Spoken Players sets it instead, as does the
/// environment variable SPOKEN_VOICE_MAX_MODELS (for trying it out).
fn max_models() -> usize {
    static MAX: OnceLock<usize> = OnceLock::new();
    *MAX.get_or_init(|| {
        let mut chosen = 0u32;
        let mut size = size_of::<u32>() as u32;
        let set = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Spoken Players"), w!("MaxModels"), RRF_RT_REG_DWORD, None,
                Some(&mut chosen as *mut u32 as *mut c_void), Some(&mut size))
        };
        let (count, why) = if set.is_ok() && chosen > 0 {
            (chosen as usize, "MaxModels".to_string())
        } else if let Some(count) = std::env::var("SPOKEN_VOICE_MAX_MODELS").ok().and_then(|v| v.parse::<usize>().ok()) {
            (count.max(1), "SPOKEN_VOICE_MAX_MODELS".to_string())
        } else {
            let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            let total = if unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() { status.ullTotalPhys } else { 8 << 30 };
            (((total >> 20) / 10 / MODEL_MB).max(2) as usize, format!("a tenth of {} GB of RAM", (total + (1 << 29)) >> 30))
        };
        log::write(&format!("keeps up to {count} model(s) loaded ({why}, ~{} MB)", count as u64 * MODEL_MB));
        count
    })
}

/// Over the limit (max_models), the models asked for longest ago are unloaded, but never `keep` (the
/// one just loaded for a line; "" after loading one ahead), one being loaded or one speaking. Models
/// loaded ahead and not asked for since go first. A model an engine instance still holds stays in
/// memory until that instance lets go of it; it is only out of the cache.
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
        // Taken meanwhile (loading again): left as it is.
        let Ok(mut model) = slot.model.try_lock() else { break };
        *model = None;
        drop(model);
        count -= 1;
        log::write(&format!("unloaded {} to make room ({count} model(s) now, up to {limit}; {})",
            key.split('|').next().unwrap_or(key), memory()));
    }
}

/// Piper's sampling for a model whose voice.json does not set it: the noise of the sound itself
/// (`noise_scale`) and of each sound's length (`noise_w`), below Piper's own 0.667 and 0.8.
const NOISE_SCALE: f32 = 0.6;
const NOISE_W: f32 = 0.65;
const LENGTH_SCALE: f32 = 1.0;

/// A number from the model's voice.json (`"inference": {"noise_scale": 0.6, ...}`, as its pack has
/// it), else `default`. The keys are unique in that file, so a plain search does; no JSON parser for
/// three numbers.
fn inference(info: &str, key: &str, default: f32) -> f32 {
    let Some(at) = info.find(&format!("\"{key}\"")) else { return default };
    let rest = info[at + key.len() + 2..].trim_start().strip_prefix(':').unwrap_or("").trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(rest.len());
    rest[..end].parse().ok().filter(|v: &f32| v.is_finite() && *v >= 0.0).unwrap_or(default)
}

/// A model's sample rate and how many speakers it has, from its voice.json without loading it (from the
/// model, loaded, where that does not say). None for a folder without a model. Looked up once.
fn model_facts(model_dir: &str, data_dir: &str) -> Option<(u32, i32)> {
    static FOUND: OnceLock<Mutex<HashMap<String, (u32, i32)>>> = OnceLock::new();
    let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(facts) = found.lock().ok()?.get(model_dir) {
        return Some(*facts);
    }
    if !Path::new(model_dir).join("model.onnx").is_file() {
        log::write(&format!("no model in {model_dir}"));
        return None;
    }
    let info = std::fs::read_to_string(format!("{model_dir}\\voice.json")).unwrap_or_default();
    let (rate, speakers) = (inference(&info, "sample_rate", 0.0) as u32, inference(&info, "n_speakers", 0.0) as i32);
    let facts = if rate > 0 && speakers > 0 {
        (rate, speakers)
    } else {
        let model = load_model(model_dir, data_dir)?;
        (model.sample_rate, model.speakers)
    };
    found.lock().ok()?.insert(model_dir.to_string(), facts);
    Some(facts)
}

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

/// The model for a line: from the cache, or loaded now (at once, on the line's own thread, whatever
/// the preloader is doing; if the preloader is loading this very model, the line waits for that and
/// raises the preloader's priority meanwhile).
fn load_model(model_dir: &str, data_dir: &str) -> Option<Arc<Model>> {
    let key = format!("{model_dir}|{data_dir}");
    let slot = slot(&key)?;
    slot.used.store(CLOCK.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
    let waited = Instant::now();
    let mut cell = match slot.model.try_lock() {
        Ok(cell) => cell,
        Err(TryLockError::WouldBlock) => {
            if slot.ahead.load(Ordering::Relaxed) {
                preloader_priority(THREAD_PRIORITY_NORMAL);
                log::write(&format!("a line wants {model_dir}, which is being loaded ahead: hurrying that along"));
            }
            slot.model.lock().ok()?
        }
        Err(TryLockError::Poisoned(_)) => return None,
    };
    if waited.elapsed().as_millis() >= 10 {
        log::write(&format!("waited {:?} for {model_dir} to finish loading", waited.elapsed()));
    }
    if let Some(model) = cell.as_ref() {
        return Some(model.clone());
    }
    let model = {
        let _loading = Counted::new(&LOADING);
        create_model(model_dir, data_dir, false)
    }?;
    *cell = Some(model.clone());
    drop(cell);
    make_room(&key);
    Some(model)
}

/// Loads a model from its folder (`ahead`: for the preloader, which only the log tells apart).
fn create_model(model_dir: &str, data_dir: &str, ahead: bool) -> Option<Arc<Model>> {
    log::write(&format!("loading {model_dir}{} ...", if ahead { " ahead" } else { "" }));
    let started = Instant::now();
    let info = std::fs::read_to_string(format!("{model_dir}\\voice.json")).unwrap_or_default();
    let (noise_scale, noise_w, length_scale) = (inference(&info, "noise_scale", NOISE_SCALE),
        inference(&info, "noise_w", NOISE_W), inference(&info, "length_scale", LENGTH_SCALE));
    let config = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            vits: OfflineTtsVitsModelConfig {
                model: Some(format!("{model_dir}\\model.onnx")),
                tokens: Some(format!("{model_dir}\\tokens.txt")),
                data_dir: Some(data_dir.to_string()),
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
        log::write(&format!("could not load the model in {model_dir} (espeak data: {data_dir})"));
        return None;
    };
    let sample_rate = u32::try_from(tts.sample_rate()).unwrap_or(DEFAULT_RATE);
    let speakers = tts.num_speakers().max(1);
    let model = Arc::new(Model { tts, sample_rate, speakers, busy: Mutex::new(()) });
    log::write(&format!("loaded {model_dir}{}: {sample_rate} Hz, {speakers} speaker(s), noise {noise_scale}/{noise_w}, {:?} ({})",
        if ahead { " ahead" } else { "" }, started.elapsed(), memory()));
    Some(model)
}

// ---- Loading ahead: the usage record and the preloader ----

/// Whether this process keeps the usage record and loads ahead, and how long after the engine was
/// loaded it starts: in the game (an exe named Wow*: Wow.exe, WowClassic.exe, ...) a minute after,
/// elsewhere (Test-Voice.ps1, Narrator, other programs) never. `Preload` (DWORD) under HKLM\SOFTWARE\Spoken
/// Players at 0 turns it off; the environment variable SPOKEN_VOICE_PRELOAD does too at 0, and at
/// any other number turns it on in any program, starting that many seconds after (for trying it out).
fn preload_after() -> Option<Duration> {
    static AFTER: OnceLock<Option<Duration>> = OnceLock::new();
    *AFTER.get_or_init(|| {
        let mut chosen = 1u32;
        let mut size = size_of::<u32>() as u32;
        let set = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Spoken Players"), w!("Preload"), RRF_RT_REG_DWORD, None,
                Some(&mut chosen as *mut u32 as *mut c_void), Some(&mut size))
        };
        if set.is_ok() && chosen == 0 {
            log::write("loading ahead is off (Preload is 0)");
            return None;
        }
        if let Some(seconds) = std::env::var("SPOKEN_VOICE_PRELOAD").ok().and_then(|v| v.trim().parse::<u64>().ok()) {
            if seconds == 0 {
                log::write("loading ahead is off (SPOKEN_VOICE_PRELOAD is 0)");
                return None;
            }
            return Some(Duration::from_secs(seconds));
        }
        let exe = std::env::current_exe().ok()?;
        let name = exe.file_name()?.to_string_lossy().to_ascii_lowercase();
        name.starts_with("wow").then_some(PRELOAD_AFTER)
    })
}

/// How long after the engine was loaded the preloader starts: well after the game's own loading.
const PRELOAD_AFTER: Duration = Duration::from_secs(60);
/// How long no line must have started or ended before the preloader loads a model, and its pause
/// between two models.
const QUIET_MS: u64 = 1500;
const BETWEEN: Duration = Duration::from_millis(500);
/// The RAM that must be left free (besides the model limit) for the preloader to load another.
const MIN_FREE_MB: u64 = 1536;
/// How often lines spoken are added to the usage record.
const SAVE_EVERY: Duration = Duration::from_secs(30);
/// A line's weight in the record halves in this many days: often counts, lately more.
const HALF_LIFE_DAYS: f64 = 7.0;

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// One model's entry in the usage record: its score (lines spoken, each halving in weight every
/// HALF_LIFE_DAYS), all its lines, and when it last spoke (Unix seconds).
#[derive(Clone, Copy, Default)]
struct Usage {
    score: f64,
    lines: u64,
    last: u64,
}

impl Usage {
    /// The score as it stands at `now`.
    fn score_at(&self, now: u64) -> f64 {
        self.score * 0.5f64.powf(now.saturating_sub(self.last) as f64 / 86400.0 / HALF_LIFE_DAYS)
    }
}

/// The record beside the log, %LOCALAPPDATA%\SpokenVoice\usage.txt: shared by every game running.
fn usage_path() -> Option<PathBuf> {
    log::folder().map(|folder| folder.join("usage.txt"))
}

/// Lines spoken since the record was last written, by (ModelDir, DataDir): (lines, when the last).
fn unsaved() -> &'static Mutex<HashMap<(String, String), (u64, u64)>> {
    static UNSAVED: OnceLock<Mutex<HashMap<(String, String), (u64, u64)>>> = OnceLock::new();
    UNSAVED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn note_use(model_dir: &str, data_dir: &str) {
    if preload_after().is_none() {
        return;
    }
    if let Ok(mut unsaved) = unsaved().lock() {
        let entry = unsaved.entry((model_dir.to_string(), data_dir.to_string())).or_default();
        entry.0 += 1;
        entry.1 = now_secs();
    }
}

/// The record as written: `score <tab> lines <tab> last <tab> ModelDir <tab> DataDir` a model.
fn read_usage() -> HashMap<(String, String), Usage> {
    let mut record = HashMap::new();
    let Some(text) = usage_path().and_then(|path| std::fs::read_to_string(path).ok()) else { return record };
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [score, lines, last, model_dir, data_dir] = fields[..] else { continue };
        let (Ok(score), Ok(lines), Ok(last)) = (score.parse::<f64>(), lines.parse::<u64>(), last.parse::<u64>()) else {
            continue;
        };
        if score.is_finite() && score >= 0.0 {
            record.insert((model_dir.to_string(), data_dir.to_string()), Usage { score, lines, last });
        }
    }
    record
}

/// Adds the lines spoken since to the record and writes it anew (through a file of its own, renamed
/// over it), leaving out models no longer installed or not heard for weeks. Nothing when no line was
/// spoken since.
fn save_usage() {
    let pending = match unsaved().lock() {
        Ok(mut unsaved) if !unsaved.is_empty() => std::mem::take(&mut *unsaved),
        _ => return,
    };
    let Some(path) = usage_path() else { return };
    let now = now_secs();
    let mut record = read_usage();
    for ((model_dir, data_dir), (lines, last)) in pending {
        let usage = record.entry((model_dir, data_dir)).or_default();
        let at = last.max(usage.last);
        usage.score = usage.score_at(at) + lines as f64;
        usage.lines += lines;
        usage.last = at;
    }
    let mut entries: Vec<_> = record.into_iter()
        .filter(|((model_dir, _), usage)| usage.score_at(now) >= 0.01 && Path::new(model_dir).join("model.onnx").is_file())
        .collect();
    entries.sort_by(|a, b| b.1.score_at(now).total_cmp(&a.1.score_at(now)));
    let mut text = String::from("# Spoken Players: the voices' models by use, for loading the likeliest ahead. Score (lines, \
        each weighing half as much a week on), lines, last spoken (Unix time), ModelDir, DataDir.\n");
    for ((model_dir, data_dir), usage) in &entries {
        text.push_str(&format!("{:.3}\t{}\t{}\t{model_dir}\t{data_dir}\n", usage.score, usage.lines, usage.last));
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, &path)).is_err() {
        let _ = std::fs::remove_file(&temporary);
        log::write(&format!("could not write {}", path.display()));
    }
}

/// The preloader's thread, for raising its priority while a line waits for it.
static PRELOADER: OnceLock<usize> = OnceLock::new();

fn preloader_priority(priority: THREAD_PRIORITY) {
    if let Some(&thread) = PRELOADER.get() {
        let _ = unsafe { SetThreadPriority(HANDLE(thread as *mut c_void), priority) };
    }
}

/// Starts the preloader's thread, in the game only (preload_after).
fn start_preloader() {
    let Some(after) = preload_after() else { return };
    let started = std::thread::Builder::new().name("spoken model preloader".into()).spawn(move || {
        if catch_unwind(|| preloader(after)).is_err() {
            log::write("panic in the preloader: no more loading ahead in this game");
        }
    });
    if started.is_err() {
        log::write("could not start the preloader: models load on their first lines");
    }
}

/// Free physical memory, in MB.
fn free_mb() -> u64 {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() { status.ullAvailPhys >> 20 } else { 0 }
}

/// Sleeps `duration`, writing the usage record whenever it is due.
fn idle(duration: Duration, saved: &mut Instant) {
    std::thread::sleep(duration);
    if saved.elapsed() >= SAVE_EVERY {
        save_usage();
        *saved = Instant::now();
    }
}

/// The preloader: at low priority, waits `after` from the engine's loading, then loads the models in
/// the usage record, most used first, one at a time, each only while no line is being spoken or loading
/// its model and none has for QUIET_MS, and only while the model limit leaves room and the PC has
/// MIN_FREE_MB to spare; it never unloads one to make room. Then it keeps writing the record.
fn preloader(after: Duration) {
    unsafe {
        if let Ok(thread) = OpenThread(THREAD_SET_INFORMATION, false, GetCurrentThreadId()) {
            let _ = PRELOADER.set(thread.0 as usize);
        }
    }
    preloader_priority(THREAD_PRIORITY_LOWEST);
    let mut saved = Instant::now();
    while log::start().elapsed() < after {
        idle(Duration::from_secs(1), &mut saved);
    }
    save_usage();
    saved = Instant::now();
    let now = now_secs();
    let mut record: Vec<_> = read_usage().into_iter()
        .filter(|((model_dir, _), _)| Path::new(model_dir).join("model.onnx").is_file())
        .collect();
    record.sort_by(|a, b| b.1.score_at(now).total_cmp(&a.1.score_at(now)));
    let limit = max_models();
    let loaded = slots().lock().map(|map| loaded_count(&map)).unwrap_or(limit);
    let name = |model_dir: &str| Path::new(model_dir).file_name().map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| model_dir.to_string());
    log::write(&format!("loading ahead: {} model(s) in the usage record ({}), {loaded} of up to {limit} loaded",
        record.len(), record.iter().map(|((model_dir, _), usage)| format!("{} {:.1}", name(model_dir), usage.score_at(now)))
            .collect::<Vec<_>>().join(", ")));
    let started = Instant::now();
    let mut count = 0;
    for (rank, ((model_dir, data_dir), _)) in record.iter().enumerate() {
        let key = format!("{model_dir}|{data_dir}");
        let Some(slot) = slot(&key) else { break };
        if slot.model.try_lock().map(|model| model.is_some()).unwrap_or(true) {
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
        if free_mb() < MIN_FREE_MB + MODEL_MB {
            log::write(&format!("loading ahead stops: {} MB of RAM free", free_mb()));
            break;
        }
        // Loaded already, or a line loading it: nothing to do.
        let Ok(mut cell) = slot.model.try_lock() else { continue };
        if cell.is_some() {
            continue;
        }
        slot.ahead.store(true, Ordering::Relaxed);
        // Below every line's tick (the less used, the lower), unless a line asked for it before.
        slot.used.fetch_max(AHEAD_TICKS - 1 - rank as u64, Ordering::Relaxed);
        let model = create_model(model_dir, data_dir, true);
        let made = model.is_some();
        *cell = model;
        slot.ahead.store(false, Ordering::Relaxed);
        drop(cell);
        preloader_priority(THREAD_PRIORITY_LOWEST);
        if made {
            count += 1;
            // A line loading another meanwhile may have filled the last place: the model asked for
            // longest ago goes, which is a model loaded ahead before any a line asked for.
            make_room("");
        }
        idle(BETWEEN, &mut saved);
    }
    log::write(&format!("loading ahead done: {count} model(s) in {:?} ({})", started.elapsed(), memory()));
    loop {
        idle(SAVE_EVERY, &mut saved);
    }
}

/// The voice a token names: its model (loaded when a line is said with it, not before: a Spanish line
/// is said with another) and speaker, and what is known of the model without loading it.
#[derive(Clone)]
struct Voice {
    sample_rate: u32,
    speakers: i32,
    model_dir: String,
    data_dir: String,
    speaker: i32,
    name: String,
}

#[implement(ISpTTSEngine, ISpObjectWithToken)]
struct Engine {
    token: Mutex<Option<ISpObjectToken>>,
    voice: Mutex<Option<Voice>>,
}

fn token_string(token: &ISpObjectToken, name: PCWSTR) -> Option<String> {
    unsafe {
        let value = token.GetStringValue(name).ok()?;
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0 as *const c_void));
        text
    }
}

fn token_dword(token: &ISpObjectToken, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    unsafe { token.GetDWORD(name, &mut value).ok()? };
    Some(value)
}

impl ISpObjectWithToken_Impl for Engine_Impl {
    fn SetObjectToken(&self, ptoken: Ref<ISpObjectToken>) -> Result<()> {
        let token = ptoken.ok()?.clone();
        // A line is coming (WoW sets up an engine for each): the preloader holds off.
        LAST_LINE.store(since_start_ms(), Ordering::Relaxed);
        let started = Instant::now();
        let number = TOKENS.fetch_add(1, Ordering::Relaxed) + 1;
        let result = catch_unwind(AssertUnwindSafe(|| {
            let name = token_string(&token, PCWSTR::null()).unwrap_or_else(|| "Spoken voice".into());
            let model_dir = token_string(&token, w!("ModelDir"));
            let data_dir = token_string(&token, w!("DataDir"));
            let (Some(model_dir), Some(data_dir)) = (model_dir, data_dir) else {
                log::write(&format!("{name}: the voice token has no ModelDir or DataDir"));
                return None;
            };
            let speaker = token_dword(&token, w!("SpeakerId")).unwrap_or(0) as i32;
            let (sample_rate, speakers) = model_facts(&model_dir, &data_dir)?;
            if log::enabled() {
                log::write(&format!("voice #{number} {name}: {:?} (from {})", started.elapsed(), caller()));
            }
            Some(Voice { sample_rate, speakers, model_dir, data_dir, speaker, name })
        }));
        match result {
            Ok(Some(voice)) => {
                *self.voice.lock().map_err(|_| E_FAIL)? = Some(voice);
                *self.token.lock().map_err(|_| E_FAIL)? = Some(token);
                Ok(())
            }
            Ok(None) => Err(E_FAIL.into()),
            Err(_) => {
                log::write("panic while loading a voice");
                Err(E_FAIL.into())
            }
        }
    }

    fn GetObjectToken(&self) -> Result<ISpObjectToken> {
        self.token.lock().map_err(|_| E_FAIL)?.clone().ok_or_else(|| E_POINTER.into())
    }
}

/// A stretch of text to say, with SAPI's adjustments as they stood for it.
struct Run {
    text: String,
    rate: i32,
    pitch: i32,
    volume: u32,
}

enum Part {
    Say(Run),
    Silence(u32),
    /// A bookmark's name: WoW's own ("Start", "End") and the addon's (`spmap:`, `spwho:`, `splang:`,
    /// `spoff:`, `spsay:`, `splid:`).
    Mark(String),
}

/// The text fragments SAPI hands over (it has already parsed any XML tags into their state),
/// joined into runs that share their rate, pitch and volume.
unsafe fn parts(mut fragment: *const SPVTEXTFRAG) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    while let Some(frag) = unsafe { fragment.as_ref() } {
        let state = &frag.State;
        let action = state.eAction;
        if action == SPVA_Speak || action == SPVA_SpellOut || action == SPVA_Pronounce {
            if !frag.pTextStart.is_null() && frag.ulTextLen > 0 {
                let units = unsafe { std::slice::from_raw_parts(frag.pTextStart.0, frag.ulTextLen as usize) };
                let text = String::from_utf16_lossy(units);
                let (rate, pitch, volume) = (state.RateAdj, state.PitchAdj.MiddleAdj, state.Volume);
                match parts.last_mut() {
                    Some(Part::Say(run)) if run.rate == rate && run.pitch == pitch && run.volume == volume => {
                        run.text.push(' ');
                        run.text.push_str(&text);
                    }
                    _ => parts.push(Part::Say(Run { text, rate, pitch, volume })),
                }
            }
        } else if action == SPVA_Silence {
            parts.push(Part::Silence(state.SilenceMSecs));
        } else if action == SPVA_Bookmark && !frag.pTextStart.is_null() && frag.ulTextLen > 0 {
            let units = unsafe { std::slice::from_raw_parts(frag.pTextStart.0, frag.ulTextLen as usize) };
            parts.push(Part::Mark(String::from_utf16_lossy(units)));
        }
        fragment = frag.pNext;
    }
    parts
}

/// Writes 16-bit samples to SAPI, all of them. False when SAPI will take no more.
fn write_samples(site: &ISpTTSEngineSite, samples: &[i16]) -> bool {
    let mut bytes: &[u8] = unsafe { std::slice::from_raw_parts(samples.as_ptr() as *const u8, samples.len() * 2) };
    while !bytes.is_empty() {
        match unsafe { site.Write(bytes.as_ptr() as *const c_void, bytes.len() as u32) } {
            Ok(0) | Err(_) => return false,
            Ok(written) => bytes = &bytes[(written as usize).min(bytes.len())..],
        }
    }
    true
}

fn aborted(site: &ISpTTSEngineSite) -> bool {
    unsafe { site.GetActions() as i32 & SPVES_ABORT.0 != 0 }
}

/// `samples` played `factor` times as fast (linear interpolation): higher by that factor, and
/// shorter; the caller made them that much slower to begin with.
fn resample(samples: &[f32], factor: f32) -> Vec<f32> {
    if (factor - 1.0).abs() < 1e-3 || samples.len() < 2 {
        return samples.to_vec();
    }
    let length = (samples.len() as f32 / factor) as usize;
    (0..length)
        .map(|i| {
            let position = i as f32 * factor;
            let index = position as usize;
            let next = (index + 1).min(samples.len() - 1);
            let weight = position - index as f32;
            samples[index] * (1.0 - weight) + samples[next] * weight
        })
        .collect()
}

impl Engine_Impl {
    fn speak(&self, mut parts: Vec<Part>, site: &ISpTTSEngineSite) -> Result<()> {
        let mut voice = self.voice.lock().map_err(|_| E_FAIL)?.clone().ok_or(E_FAIL)?;
        if let Some(speaker) = take_speaker(&mut parts, voice.speakers) {
            voice.speaker = speaker;
        }
        // The voice the line was sent to, for one it goes to instead that turns out not to load.
        let sent = voice.clone();
        // The addon's group map: kept, not said. (Its voice is the player's own: loaded ahead by it.)
        if parts.iter().any(|part| matches!(part, Part::Mark(mark) if take_group(mark))) {
            load_model(&voice.model_dir, &voice.data_dir);
            return Ok(());
        }
        // A line whose sender the game hid from the addon: in that member's voice.
        let who = parts.iter().find_map(|part| match part {
            Part::Mark(mark) => mark.strip_prefix("spwho:").map(str::to_string),
            _ => None,
        });
        if let Some(who) = who {
            match member(&who) {
                Some(member) if member.muted => return Ok(()),
                Some(member) => {
                    if !member.voice.eq_ignore_ascii_case(&voice.name) {
                        let routed = voice_dirs(&member.voice).and_then(|(model_dir, data_dir)| {
                            let (sample_rate, speakers) = model_facts(&model_dir, &data_dir)?;
                            Some(Voice { sample_rate, speakers, model_dir, data_dir, speaker: 0, name: member.voice.clone() })
                        });
                        // SAPI was told the sent voice's sample rate (GetOutputFormat): a model of
                        // another rate would play too fast or too slow. (All are 22050 Hz today.)
                        if let Some(routed) = routed.filter(|r| r.sample_rate == voice.sample_rate) {
                            voice = routed;
                        }
                    }
                    if (0..voice.speakers).contains(&member.speaker) {
                        voice.speaker = member.speaker;
                    }
                    for part in parts.iter_mut() {
                        if let Part::Say(run) = part {
                            run.pitch += member.pitch;
                            run.volume = run.volume * member.volume / 100;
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
        // A Spanish line, to a voice with a Spanish voice installed: in that one. The addon may send
        // the line as a language's voices say it (`spsay:<language>:`, its replacements in that
        // language: said as it is), the line without linked names (`splid:`, the client's own
        // language: what is judged), a language this line is in (`splang:<language>`, `en` for
        // none but English) or never in (`spoff:<language>`, its setting off).
        let mut model = None;
        let forced = mark_text(&parts, "splang:").map(str::to_string);
        let off = parts.iter().any(|part| matches!(part, Part::Mark(mark) if mark == "spoff:es"));
        if forced.as_deref() != Some("en") && !off {
            if let Some((dir, speaker)) = spanish_voice(&voice.model_dir, voice.speaker) {
                let said: String = parts.iter().filter_map(|part| match part {
                    Part::Say(run) => Some(run.text.as_str()),
                    _ => None,
                }).collect::<Vec<_>>().join(" ");
                // Never the addon's Spanish wording: its Spanish replacements would tip the scale.
                let judged = mark_text(&parts, "splid:").unwrap_or(&said);
                let spanish = forced.as_deref() == Some("es") || lang::is_spanish(judged);
                if log::enabled() {
                    log::write(&format!("language: {} (Spanish {:.2}) for {judged:?}", if spanish { "es" } else { "en" },
                        lang::spanish_chance(judged)));
                }
                if spanish {
                    // SAPI was told the sent voice's sample rate: a model of another would play wrong.
                    model = load_model(&dir, &voice.data_dir).filter(|m| m.sample_rate == voice.sample_rate);
                    if model.is_some() {
                        let alt = mark_text(&parts, "spsay:es:").map(str::to_string);
                        parts = spanish_parts(parts, alt.as_deref());
                        voice = Voice { model_dir: dir, speaker, name: format!("{} (Spanish)", voice.name), ..voice };
                    }
                }
            }
        }
        // Any other line: its voice's model, loaded only now, else the one of the voice it was sent to.
        let model = match model.or_else(|| load_model(&voice.model_dir, &voice.data_dir)) {
            Some(model) => model,
            None => {
                voice = sent;
                load_model(&voice.model_dir, &voice.data_dir).ok_or(E_FAIL)?
            }
        };
        let base_rate = unsafe { site.GetRate() }.unwrap_or(0);
        let base_volume = unsafe { site.GetVolume() }.unwrap_or(100) as f32 / 100.0;
        // A line heard, for the usage record; not the addon's warm-up lines, which it says at volume 0.
        if base_volume > 0.0 && parts.iter().any(|part| matches!(part, Part::Say(run) if !run.text.trim().is_empty())) {
            note_use(&voice.model_dir, &voice.data_dir);
        }
        for part in parts {
            if aborted(site) {
                return Ok(());
            }
            match part {
                Part::Silence(ms) => {
                    let count = (voice.sample_rate as u64 * ms as u64 / 1000) as usize;
                    if !write_samples(site, &vec![0i16; count]) {
                        return Ok(());
                    }
                }
                Part::Say(run) => {
                    if !self.say(&voice, &model, &run, base_rate, base_volume, site) {
                        return Ok(());
                    }
                }
                Part::Mark(_) => {}
            }
        }
        Ok(())
    }

    /// One run, sentence by sentence. False when it was stopped or SAPI took no more.
    fn say(&self, voice: &Voice, model: &Model, run: &Run, base_rate: i32, base_volume: f32,
           site: &ISpTTSEngineSite) -> bool {
        // SAPI's rate is -10 to 10, a third to three times as fast; its pitch is taken as
        // semitones, a few at most, by which the speech is shifted.
        let rate = (base_rate + run.rate).clamp(-10, 10) as f32;
        let speed = 3f32.powf(rate / 10.0).clamp(0.4, 2.5);
        let semitones = run.pitch.clamp(-6, 6) as f32;
        let shift = 2f32.powf(semitones / 12.0);
        let gain = base_volume * (run.volume.min(100) as f32 / 100.0);

        let config = GenerationConfig { speed: speed / shift, sid: voice.speaker, ..Default::default() };
        let stopped = Arc::new(AtomicBool::new(false));
        let callback_site = site.clone();
        let callback_stopped = stopped.clone();
        let callback = move |chunk: &[f32], _progress: f32| -> bool {
            if aborted(&callback_site) {
                callback_stopped.store(true, Ordering::Relaxed);
                return false;
            }
            let pcm: Vec<i16> = resample(chunk, shift)
                .iter()
                .map(|s| (s * gain * 32767.0).clamp(-32768.0, 32767.0) as i16)
                .collect();
            if !write_samples(&callback_site, &pcm) {
                callback_stopped.store(true, Ordering::Relaxed);
                return false;
            }
            true
        };
        let started = Instant::now();
        let _turn = model.busy.lock();
        let audio = model.tts.generate_with_config(&run.text, &config, Some(callback));
        if audio.is_none() {
            log::write(&format!("{}: nothing made for {:?}", voice.name, run.text));
        } else if log::enabled() {
            log::write(&format!("{} (speaker {}): {:?} in {:?} (speed {speed:.2}, shift {semitones})",
                voice.name, voice.speaker, run.text, started.elapsed()));
        }
        !stopped.load(Ordering::Relaxed)
    }

    fn sample_rate(&self) -> u32 {
        self.voice.lock().ok().and_then(|v| v.as_ref().map(|v| v.sample_rate)).unwrap_or(DEFAULT_RATE)
    }
}

impl ISpTTSEngine_Impl for Engine_Impl {
    fn Speak(&self, flags: u32, format: *const GUID, wave: *const WAVEFORMATEX, fragments: *const SPVTEXTFRAG,
             site: Ref<ISpTTSEngineSite>) -> Result<()> {
        let rate = unsafe { wave.as_ref() }.map(|w| (w.nSamplesPerSec, w.wBitsPerSample, w.nChannels));
        if log::enabled() {
            log::write(&format!("speak: flags {flags:#x}, format {:?}, wave {rate:?} (from {})", unsafe { format.as_ref() },
                caller()));
        }
        let started = Instant::now();
        let site = site.ok()?.clone();
        if log::enabled() {
            // Each fragment as SAPI hands it over: what the program's text became on the way.
            let mut fragment = fragments;
            while let Some(frag) = unsafe { fragment.as_ref() } {
                let text = if frag.pTextStart.is_null() { String::new() } else {
                    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(frag.pTextStart.0, frag.ulTextLen as usize) })
                };
                log::write(&format!("  fragment: action {}, offset {}, {text:?}", frag.State.eAction.0, frag.ulTextSrcOffset));
                fragment = frag.pNext;
            }
        }
        LAST_LINE.store(since_start_ms(), Ordering::Relaxed);
        let speaking = Counted::new(&SPEAKING);
        let result = match catch_unwind(AssertUnwindSafe(|| {
            let parts = unsafe { parts(fragments) };
            self.speak(parts, &site)
        })) {
            Ok(result) => result,
            Err(_) => {
                log::write("panic while speaking");
                Err(E_FAIL.into())
            }
        };
        drop(speaking);
        LAST_LINE.store(since_start_ms(), Ordering::Relaxed);
        if log::enabled() {
            log::write(&format!("speak done in {:?}", started.elapsed()));
        }
        result
    }

    fn GetOutputFormat(&self, _target_format: *const GUID, _target_wave: *const WAVEFORMATEX,
                       output_format: *mut GUID, output_wave: *mut *mut WAVEFORMATEX) -> Result<()> {
        if output_format.is_null() || output_wave.is_null() {
            return Err(E_POINTER.into());
        }
        let rate = self.sample_rate();
        if log::enabled() {
            log::write(&format!("output format asked (target {:?}): giving PCM {rate} Hz 16-bit mono",
                unsafe { _target_format.as_ref() }));
        }
        unsafe {
            let wave = CoTaskMemAlloc(size_of::<WAVEFORMATEX>()) as *mut WAVEFORMATEX;
            if wave.is_null() {
                return Err(E_FAIL.into());
            }
            wave.write(WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            });
            *output_format = SPDFID_WAVEFORMATEX;
            *output_wave = wave;
        }
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let number = INSTANCES.fetch_add(1, Ordering::Relaxed) + 1;
        if log::enabled() {
            log::write(&format!("engine instance #{number} (from {})", caller()));
        }
        let engine: IUnknown = Engine { token: Mutex::new(None), voice: Mutex::new(None) }.into();
        unsafe { engine.query(iid, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// Notes when and where the engine was loaded, nothing more: the loader lock is held here, so the
/// log line waits for the first call (`announce`).
#[unsafe(no_mangle)]
pub extern "system" fn DllMain(module: *mut c_void, reason: u32, _reserved: *mut c_void) -> BOOL {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        MODULE.store(module as usize, Ordering::Relaxed);
        log::start();
    }
    true.into()
}

/// COM's way in: the class factory for this engine's CLSID.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, iid: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if clsid.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    announce();
    unsafe {
        *object = std::ptr::null_mut();
        if *clsid != CLSID_SPOKEN_VOICE {
            log::write(&format!("asked for an unknown class {:?}", *clsid));
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = Factory.into();
        let result = factory.query(iid, object);
        let number = FACTORIES.fetch_add(1, Ordering::Relaxed) + 1;
        if log::enabled() {
            log::write(&format!("class factory #{number} requested (interface {:?}): {result:?} (from {})", *iid, caller()));
        }
        result
    }
}

/// Never unloaded once loaded: the models it holds are what makes the next line quick.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voices folder as the setup lays it out, from the packs here: models and Spanish twins.
    fn voices(name: &str, folders: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("spoken-voice-test-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
        for (folder, from) in folders {
            let into = root.join(folder);
            std::fs::create_dir_all(&into).unwrap();
            std::fs::copy(dist.join(from).join("voice.json"), into.join("voice.json")).unwrap();
            std::fs::write(into.join("model.onnx"), b"").unwrap();  // only looked for
        }
        root
    }

    #[test]
    fn spanish_voices_found() {
        let root = voices("found", &[
            ("orc_male", "voices-info/orc_male"), ("orc_male.es", "voices-info-es/orc_male"),
            ("draenei_female", "voices-info/draenei_female"), ("human_female.es", "voices-info-es/human_female"),
            ("leaders", "voices-info/leaders"), ("undead_female.es", "voices-info-es/undead_female"),
            ("murloc", "voices-info/murloc"), ("worgen_male", "voices-info/worgen_male"),
        ]);
        let dir = |f: &str| root.join(f).to_string_lossy().into_owned();
        // Its twin, the same speaker (Thrall is 4 in both).
        assert_eq!(spanish_voice(&dir("orc_male"), 4), Some((dir("orc_male.es"), 4)));
        // No twin: its stand-in's, the player as the player, anyone else one of its everyday voices.
        assert_eq!(spanish_voice(&dir("draenei_female"), 0), Some((dir("human_female.es"), 0)));
        let (to, speaker) = spanish_voice(&dir("draenei_female"), 3).unwrap();
        let names = speakers_of(&to);
        assert!(to == dir("human_female.es") && (names[speaker as usize] == "player" || names[speaker as usize].starts_with("spoken_")));
        // Sylvanas by the undead woman; a leader whose stand-in is not installed, none.
        let sylvanas = speakers_of(&dir("leaders")).iter().position(|s| s == "sylvanas").unwrap() as i32;
        assert_eq!(spanish_voice(&dir("leaders"), sylvanas).map(|v| v.0), Some(dir("undead_female.es")));
        assert_eq!(spanish_voice(&dir("leaders"), 0), None);
        // Several stand-ins: the first one installed (a retail install has no Skyborne).
        let retail = voices("retail", &[("bloodelf_male", "voices-info/bloodelf_male"), ("nightelf_male.es", "voices-info-es/nightelf_male")]);
        let blood_elf = retail.join("bloodelf_male").to_string_lossy().into_owned();
        assert_eq!(spanish_voice(&blood_elf, 0).map(|v| v.0), Some(retail.join("nightelf_male.es").to_string_lossy().into_owned()));
        // The murlocs keep theirs; a race whose stand-in is not installed, none.
        assert_eq!(spanish_voice(&dir("murloc"), 0), None);
        assert_eq!(spanish_voice(&dir("worgen_male"), 0), None);
    }

    /// What voice.json says of a model is known without loading it (these hold an empty model.onnx).
    #[test]
    fn facts_without_loading() {
        let root = voices("facts", &[("orc_male", "voices-info/orc_male"), ("orc_male.es", "voices-info-es/orc_male")]);
        for folder in ["orc_male", "orc_male.es"] {
            let dir = root.join(folder).to_string_lossy().into_owned();
            assert_eq!(model_facts(&dir, ""), Some((22050, speakers_of(&dir).len() as i32)));
        }
        assert_eq!(model_facts(&root.join("none").to_string_lossy(), ""), None);
    }

    #[test]
    fn spanish_parts_take_the_addons_wording() {
        let run = |text: &str| Part::Say(Run { text: text.into(), rate: 0, pitch: 2, volume: 100 });
        let parts = vec![Part::Mark("spsay:es:gg que tal".into()), run("good game"), run("what's up")];
        let out = spanish_parts(parts, Some("gg que tal"));
        let said: Vec<&str> = out.iter().filter_map(|p| match p { Part::Say(r) => Some(r.text.as_str()), _ => None }).collect();
        assert_eq!(said, ["gg que tal"]);  // the addon's wording as it is: its replacements are done
        let out = spanish_parts(vec![run("ok vamos")], Some(""));
        assert!(matches!(&out[0], Part::Say(r) if r.text == "ok vamos"));  // the same in both: as it is
        let out = spanish_parts(vec![run("xq no")], None);
        assert!(matches!(&out[0], Part::Say(r) if r.text == "porque no" && r.pitch == 2));
    }

    /// A Spanish model of the pack here, loaded as the engine loads it, saying a line: written to
    /// SPOKEN_VOICE_TEST_WAV (a WAV file) to hear it. Only when that is set and the pack is here.
    #[test]
    fn spanish_model_speaks() {
        let Ok(wav) = std::env::var("SPOKEN_VOICE_TEST_WAV") else { return };
        let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
        let model_dir = dist.join("voices-es").join("orc_male");
        let data_dir = dist.join("espeak-ng-data");
        let model = create_model(&model_dir.to_string_lossy(), &data_dir.to_string_lossy(), false).expect("loads");
        let line = lang::spanish_text("alguien q tanquee para minas? xq vamos ya, gg");
        let config = GenerationConfig { speed: 1.0, sid: 4, ..Default::default() };
        let audio = model.tts.generate_with_config(&line, &config, None::<fn(&[f32], f32) -> bool>).expect("speaks");
        let samples = audio.samples();
        assert!(samples.len() > model.sample_rate as usize, "under a second of speech");
        let mut out = Vec::new();
        let bytes = (samples.len() * 2) as u32;
        out.extend(b"RIFF"); out.extend((36 + bytes).to_le_bytes()); out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes()); out.extend(1u16.to_le_bytes()); out.extend(1u16.to_le_bytes());
        out.extend(model.sample_rate.to_le_bytes()); out.extend((model.sample_rate * 2).to_le_bytes());
        out.extend(2u16.to_le_bytes()); out.extend(16u16.to_le_bytes()); out.extend(b"data"); out.extend(bytes.to_le_bytes());
        for s in samples { out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()); }
        std::fs::write(&wav, out).unwrap();
    }
}
