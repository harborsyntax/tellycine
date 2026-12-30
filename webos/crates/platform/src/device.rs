//! What the TV is and what it lets the app use, for the log. No serial numbers or addresses.

use std::ffi::CStr;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::time::Duration;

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

/// Has the thread it's called on give way to everything else, so its work can't disturb the picture.
pub fn give_way() {
    // SAFETY: only affects this thread, by its number.
    unsafe {
        let thread = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS as _, thread, 15);
    }
}

/// How long the processor has spent on the thread it's called on, which leaves out waiting.
pub fn worked() -> Duration {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: it fills in what it's given.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// This TV's address on the network it's on, if it's on one.
pub fn address() -> Option<Ipv4Addr> {
    // Nothing's sent: this only has the system work out which way it would go.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// The time in seconds since 1970.
pub fn now() -> i64 {
    // SAFETY: a null pointer means it's only returned.
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

/// A time where the TV is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Local {
    pub year: i32,
    /// From 0.
    pub day_of_year: i32,
    /// From 0, for Sunday.
    pub weekday: usize,
    pub hour: i32,
    pub minute: i32,
}

pub fn local(time: i64) -> Local {
    // SAFETY: it fills in what it's given, and an all-zero `tm` is valid.
    let local = unsafe {
        let mut local: libc::tm = std::mem::zeroed();
        libc::localtime_r(&(time as libc::time_t), &mut local);
        local
    };
    Local {
        year: local.tm_year + 1900,
        day_of_year: local.tm_yday,
        weekday: local.tm_wday.clamp(0, 6) as usize,
        hour: local.tm_hour,
        minute: local.tm_min,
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
    let time = local(now());
    lines.push(format!("time: {}:{:02}", time.hour, time.minute));
    lines
}

#[cfg(test)]
mod tests {
    use super::{field, local, now};

    #[test]
    fn days_and_times_go_together() {
        let (today, tomorrow) = (local(now()), local(now() + 24 * 60 * 60));
        assert_eq!((today.weekday + 1) % 7, tomorrow.weekday);
        assert!(today.year >= 2024 && today.hour < 24 && today.minute < 60);
    }

    #[test]
    fn fields_are_read_from_one_line_or_many() {
        let json = "{\"webos_release\":\"5.6.2\",\n \"core_os_release\": \"5.6.2-21\"}";
        assert_eq!(field(json, "webos_release").as_deref(), Some("5.6.2"));
        assert_eq!(field(json, "core_os_release").as_deref(), Some("5.6.2-21"));
        assert_eq!(field(json, "release"), None);
    }
}
