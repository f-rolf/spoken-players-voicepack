//! The engine's log, as on Windows: `engine.log` in the folder the extension names (its sandbox's
//! `Library/Logs/SpokenVoice`), written only while a file named `verbose` is beside it (made by hand,
//! to look into something): nothing of it goes to the disk otherwise. Each line has the local time to
//! the millisecond, the process and the thread. Over 8 MB, it moves to `engine.old.log`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_SIZE: u64 = 8 << 20;

struct Log {
    folder: PathBuf,
    file: Option<File>,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

/// When the engine was loaded (its first call).
pub fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// Names the log's folder, where the usage record is kept too, and makes it (the first call decides).
pub fn open(folder: PathBuf) {
    start();
    LOG.get_or_init(|| {
        let _ = fs::create_dir_all(&folder);
        Mutex::new(Log { folder, file: None })
    });
}

fn open_file(folder: &std::path::Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(folder.join("engine.log")).ok()
}

/// The log's folder, where the usage record is kept too.
pub fn folder() -> Option<PathBuf> {
    LOG.get().and_then(|log| log.lock().ok().map(|log| log.folder.clone()))
}

/// Whether the log is written (a file named `verbose` in its folder), every line spoken included.
pub fn enabled() -> bool {
    folder().is_some_and(|folder| folder.join("verbose").exists())
}

pub fn write(text: &str) {
    if !enabled() {
        return;
    }
    let Some(log) = LOG.get() else { return };
    let Ok(mut log) = log.lock() else { return };
    let line = format!("{} [{}:{:?}] +{}ms {}\n", local_time(), std::process::id(),
        std::thread::current().id(), start().elapsed().as_millis(), text);
    // macOS runs the extension once per app that speaks, all writing this log: one that finds the
    // log moved by another (its file no longer engine.log) opens the new one instead of moving it.
    let folder = log.folder.clone();
    let current = fs::metadata(folder.join("engine.log")).ok();
    let ours = log.file.as_ref().and_then(|f| f.metadata().ok());
    let same = matches!((&current, &ours), (Some(c), Some(o)) if (c.dev(), c.ino()) == (o.dev(), o.ino()));
    if !same {
        log.file = open_file(&folder);
    } else if current.is_some_and(|c| c.len() > MAX_SIZE) {
        // Moved by one process only: under the lock, and only if it is still ours and still too big.
        let _lock = Lock::new(&folder.join("engine.lock"));
        let still = fs::metadata(folder.join("engine.log")).ok();
        if still.as_ref().is_some_and(|c| ours.as_ref().is_some_and(|o| (c.dev(), c.ino()) == (o.dev(), o.ino()))
            && c.len() > MAX_SIZE)
        {
            let _ = fs::rename(folder.join("engine.log"), folder.join("engine.old.log"));
        }
        log.file = open_file(&folder);
    }
    if let Some(file) = log.file.as_mut() {
        let _ = file.write_all(line.as_bytes());
    }
}

unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}
const LOCK_EX: i32 = 2;

/// A lock across processes (flock on a file of its own), held while it lives.
pub struct Lock {
    _file: Option<File>,
}

impl Lock {
    pub fn new(path: &std::path::Path) -> Lock {
        use std::os::fd::AsRawFd;
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(path).ok();
        if let Some(file) = &file {
            unsafe { flock(file.as_raw_fd(), LOCK_EX) };
        }
        Lock { _file: file }
    }
}
// Closing the file (as Lock drops) lets go of the lock.

#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: std::ffi::c_long,
    zone: *const std::ffi::c_char,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, result: *mut Tm) -> *mut Tm;
}

/// "2026-12-06 14:03:07.123", local time.
fn local_time() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as i64;
    let mut tm = Tm { sec: 0, min: 0, hour: 0, mday: 0, mon: 0, year: 0, wday: 0, yday: 0, isdst: 0, gmtoff: 0,
        zone: std::ptr::null() };
    if unsafe { localtime_r(&secs, &mut tm) }.is_null() {
        return format!("{secs}.{:03}", now.subsec_millis());
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}", tm.year + 1900, tm.mon + 1, tm.mday, tm.hour, tm.min, tm.sec,
        now.subsec_millis())
}
