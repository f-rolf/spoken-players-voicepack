//! A log file, %LOCALAPPDATA%\SpokenVoice\engine.log, written only while a file named `verbose`
//! sits next to it (made by hand, to look into something): then the models loaded and anything that
//! went wrong, and every call and line spoken too. Without it nothing is written to the disk. Each
//! line has the time to the millisecond, the process, the thread (and its name, where the program
//! gave it one) and the milliseconds since the engine was loaded. Every line also goes to
//! OutputDebugString, which writes nothing to the disk: a debug-output viewer (Sysinternals
//! DebugView) sees it, `verbose` or not.
//!
//! The folder comes from Windows (the user's known folder), not from the environment, which a
//! program can start another without; failing that %LOCALAPPDATA%, AppData\LocalLow, %TEMP%,
//! C:\Users\Public, each \SpokenVoice. It holds the usage record too (lib.rs). Over 8 MB, the log
//! moves to engine.old.log and starts again.

use std::fs::{File, OpenOptions, create_dir_all, rename};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, GetThreadDescription};
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{GUID, HSTRING};

const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// When the engine was loaded (DllMain), for the milliseconds since.
pub fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text.map(PathBuf::from)
    }
}

/// The engine's folder, made if need be: the first of the candidates where that works.
fn base() -> &'static Option<PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let candidates = [
            known_folder(&FOLDERID_LocalAppData),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            known_folder(&FOLDERID_LocalAppDataLow),
            std::env::var_os("TEMP").map(PathBuf::from),
            Some(PathBuf::from(r"C:\Users\Public")),
        ];
        candidates.into_iter().flatten().map(|base| base.join("SpokenVoice"))
            .find(|folder| create_dir_all(folder).is_ok())
    })
}

/// The log file, opened on the first line written while `verbose` is there (moved aside first
/// when over MAX_BYTES).
fn file() -> &'static Option<Mutex<File>> {
    static FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = base().as_ref()?.join("engine.log");
        if path.metadata().is_ok_and(|m| m.len() > MAX_BYTES) {
            let _ = rename(&path, path.with_file_name("engine.old.log"));
        }
        OpenOptions::new().create(true).append(true).open(&path).ok().map(Mutex::new)
    })
}

/// The engine's folder (the log's, if it is written, and the usage record's), if any.
pub fn folder() -> Option<&'static PathBuf> {
    base().as_ref()
}

/// Whether the log is written (`verbose` is there), every spoken line included.
pub fn enabled() -> bool {
    folder().is_some_and(|folder| folder.join("verbose").exists())
}

/// The calling thread: its ID and, if it has one, its name.
pub fn thread() -> String {
    unsafe {
        let id = GetCurrentThreadId();
        let name = GetThreadDescription(GetCurrentThread()).ok().and_then(|text| {
            let name = text.to_string().ok();
            LocalFree(Some(HLOCAL(text.0 as *mut _)));
            name.filter(|n| !n.is_empty())
        });
        match name {
            Some(name) => format!("{id} {name}"),
            None => id.to_string(),
        }
    }
}

pub fn write(line: &str) {
    let time = unsafe { GetLocalTime() };
    let since = start().elapsed().as_millis();
    let text = format!("{}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{}:{}] +{since}ms {line}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond, time.wMilliseconds,
        std::process::id(), thread());
    unsafe { OutputDebugStringW(&HSTRING::from(format!("SpokenVoice: {text}\n"))) };
    if !enabled() {
        return;
    }
    if let Some(file) = file() {
        if let Ok(mut file) = file.lock() {
            let _ = writeln!(file, "{text}");
        }
    }
}
