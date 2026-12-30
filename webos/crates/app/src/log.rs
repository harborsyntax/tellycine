//! The log: `tellycine.log` beside the program, started again each time the app opens. The one before
//! is kept as `tellycine.last.log`.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Log {
    start: Instant,
    file: Option<Mutex<File>>,
}

static LOG: OnceLock<Log> = OnceLock::new();

/// Opens the log, and says where it is. Falls back to /tmp where the app can't write its own folder.
pub fn start(start: Instant) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("tellycine.log")));
    let opened = beside.into_iter().chain([PathBuf::from("/tmp/tellycine.log")]).find_map(|path| {
        let _ = std::fs::rename(&path, path.with_extension("last.log"));
        File::create(&path).ok().map(|file| (path, file))
    });
    let (path, file) = opened.unzip();
    let _ = LOG.set(Log { start, file: file.map(Mutex::new) });
    std::panic::set_hook(Box::new(|info| write(&format!("CRASH {info}"))));
    path
}

pub fn write(line: &str) {
    let Some(log) = LOG.get() else { return };
    let line = format!("{:9.3} {line}\n", log.start.elapsed().as_secs_f64());
    eprint!("{line}");
    if let Some(file) = &log.file {
        // Straight to the file each time, so nothing is lost if the app is stopped.
        let _ = file.lock().unwrap_or_else(|e| e.into_inner()).write_all(line.as_bytes());
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
