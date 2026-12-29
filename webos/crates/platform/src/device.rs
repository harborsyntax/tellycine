//! What the TV is and what it lets the app use, for the log. No serial numbers or addresses.

use std::ffi::{CStr, CString};
use std::fs;

/// The functions of LG's player the app will need. `Feed` returns a C++ string, so its name
/// differs between the C++ libraries of older and newer TVs: either will do.
const PLAYER: &str = "libplayerAPIs.so.1";
const PLAYER_FUNCTIONS: [(&str, &[&str]); 8] = [
    ("create", &["_ZN17StarfishMediaAPIsC1EPKc"]),
    ("load", &["_ZN17StarfishMediaAPIs4LoadEPKcPFvixS1_PvES2_"]),
    ("feed", &["_ZN17StarfishMediaAPIs4FeedB5cxx11EPKc", "_ZN17StarfishMediaAPIs4FeedEPKc"]),
    ("play", &["_ZN17StarfishMediaAPIs4PlayEv"]),
    ("flush", &["_ZN17StarfishMediaAPIs5flushEv"]),
    ("set time to decode", &["_ZN17StarfishMediaAPIs15setTimeToDecodeEPKc"]),
    (
        "change sound format",
        &["_ZN17StarfishMediaAPIs16changeAudioCodecERKNSt7__cxx1112basic_stringIcSt11char_traitsIcESaIcEEES7_"],
    ),
    ("unload", &["_ZN17StarfishMediaAPIs6UnloadEv"]),
];
const LIBRARIES: [&str; 5] =
    ["libNDL_directmedia.so.1", "libluna-service2.so.3", "libhelpers.so.2", "libasound.so.2", "libpulse-simple.so.0"];

fn text(bytes: &[libc::c_char]) -> String {
    // SAFETY: uname ends each of its fields with a zero.
    unsafe { CStr::from_ptr(bytes.as_ptr()) }.to_string_lossy().into_owned()
}

/// A field of a JSON file on the TV, by name: enough for its flat files, without a JSON reader.
fn field(json: &str, name: &str) -> Option<String> {
    let rest = json.split_once(&format!("\"{name}\""))?.1.trim_start().strip_prefix(':')?.trim_start();
    Some(rest.strip_prefix('"')?.split_once('"')?.0.to_owned())
}

fn meminfo(name: &str) -> Option<u64> {
    let all = fs::read_to_string("/proc/meminfo").ok()?;
    let line = all.lines().find(|l| l.starts_with(name))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb / 1024)
}

/// Memory this process holds, in MB.
pub fn memory_used() -> Option<u64> {
    let all = fs::read_to_string("/proc/self/status").ok()?;
    let line = all.lines().find(|l| l.starts_with("VmRSS"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb / 1024)
}

fn library(name: &str, functions: &[(&str, &[&str])]) -> String {
    let file = CString::new(name).unwrap();
    // SAFETY: the name is a C string; the library is one of LG's own, and stays loaded.
    let handle = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_LAZY) };
    if handle.is_null() {
        return format!("{name}: not available");
    }
    let missing: Vec<_> = functions
        .iter()
        .filter(|(_, symbols)| {
            !symbols.iter().any(|s| {
                let symbol = CString::new(*s).unwrap();
                // SAFETY: the library is loaded and the name is a C string.
                !unsafe { libc::dlsym(handle, symbol.as_ptr()) }.is_null()
            })
        })
        .map(|(what, _)| *what)
        .collect();
    match (functions.is_empty(), missing.is_empty()) {
        (true, _) => format!("{name}: loads"),
        (_, true) => format!("{name}: loads, with every function needed"),
        _ => format!("{name}: loads, without {}", missing.join(", ")),
    }
}

pub fn report() -> Vec<String> {
    let mut lines = Vec::new();
    // SAFETY: uname fills in the struct it's given; an all-zero one is valid.
    let system = unsafe {
        let mut system: libc::utsname = std::mem::zeroed();
        libc::uname(&mut system);
        system
    };
    lines.push(format!("system: {} {} {}", text(&system.sysname), text(&system.release), text(&system.machine)));
    #[cfg(target_env = "gnu")]
    // SAFETY: returns a C string that lives as long as the process.
    lines.push(format!("C library: {}", unsafe { CStr::from_ptr(libc::gnu_get_libc_version()) }.to_string_lossy()));

    let os = fs::read_to_string("/var/run/nyx/os_info.json").unwrap_or_default();
    let device = fs::read_to_string("/var/run/nyx/device_info.json").unwrap_or_default();
    for (label, json, name) in [
        ("webOS", &os, "webos_release"),
        ("webOS build", &os, "core_os_release"),
        ("firmware", &os, "webos_manufacturing_version"),
        ("board", &device, "board_type"),
        ("memory", &device, "ram_size"),
    ] {
        lines.push(format!("{label}: {}", field(json, name).unwrap_or_else(|| "not readable".into())));
    }
    if let (Some(total), Some(free)) = (meminfo("MemTotal"), meminfo("MemAvailable")) {
        lines.push(format!("memory free: {free} of {total} MB"));
    }
    // SAFETY: always succeeds.
    lines.push(format!("user: {}", unsafe { libc::getuid() }));
    lines.push(library(PLAYER, &PLAYER_FUNCTIONS));
    lines.extend(LIBRARIES.iter().map(|name| library(name, &[])));
    lines
}

#[cfg(test)]
mod tests {
    use super::field;

    #[test]
    fn fields_are_read_from_one_line_or_many() {
        let json = "{\"webos_release\":\"5.6.2\",\n \"core_os_release\": \"5.6.2-21\"}";
        assert_eq!(field(json, "webos_release").as_deref(), Some("5.6.2"));
        assert_eq!(field(json, "core_os_release").as_deref(), Some("5.6.2-21"));
        assert_eq!(field(json, "release"), None);
    }
}
