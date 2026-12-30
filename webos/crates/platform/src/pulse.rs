//! Plays sound through PulseAudio, which the TV mixes its apps' sounds with.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::time::Duration;

/// Where the TV's is. On a PC it's wherever the library finds it.
const SERVER: Option<&CStr> = if cfg!(target_arch = "arm") { Some(c"unix:/var/run/pulse/native") } else { None };
const PLAYBACK: c_int = 1;
/// 16-bit samples, the low byte first.
const S16LE: c_int = 3;
/// How much to keep ready to be heard: enough that a busy moment isn't, and little enough that a new
/// volume is heard at once.
const AHEAD: Duration = Duration::from_millis(100);

#[repr(C)]
struct Spec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct Buffer {
    most: u32,
    ahead: u32,
    before: u32,
    least: u32,
    recording: u32,
}

type New = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    c_int,
    *const c_char,
    *const c_char,
    *const Spec,
    *const c_void,
    *const Buffer,
    *mut c_int,
) -> *mut c_void;

/// One sound among those the TV mixes, in stereo.
pub struct Sound {
    stream: *mut c_void,
    write: unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int,
    latency: unsafe extern "C" fn(*mut c_void, *mut c_int) -> u64,
    flush: unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int,
    free: unsafe extern "C" fn(*mut c_void),
}

// SAFETY: it's only used from one thread at a time, as `&mut self` ensures, and isn't tied to any.
unsafe impl Send for Sound {}

impl Sound {
    // Each function's type is given by the field it's put in.
    #[expect(clippy::missing_transmute_annotations)]
    pub fn open(name: &CStr, rate: u32) -> Result<Sound, String> {
        // SAFETY: the types are those of PulseAudio's header, and what's pointed to lasts for the call.
        unsafe {
            let library = libc::dlopen(c"libpulse-simple.so.0".as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return Err("there's no PulseAudio".into());
            }
            let find = |name: &CStr| {
                let function = libc::dlsym(library, name.as_ptr());
                if function.is_null() { Err(format!("PulseAudio has no {name:?}")) } else { Ok(function) }
            };
            macro_rules! function {
                ($name:literal) => {
                    std::mem::transmute::<*mut c_void, _>(find($name)?)
                };
            }
            let new: New = function!(c"pa_simple_new");
            let mut sound = Sound {
                stream: null_mut(),
                write: function!(c"pa_simple_write"),
                latency: function!(c"pa_simple_get_latency"),
                flush: function!(c"pa_simple_flush"),
                free: function!(c"pa_simple_free"),
            };
            let spec = Spec { format: S16LE, rate, channels: 2 };
            // As it likes, but for how far ahead.
            let ahead = (rate as u64 * 4 * AHEAD.as_millis() as u64 / 1000) as u32;
            let buffer = Buffer { most: u32::MAX, ahead, before: u32::MAX, least: u32::MAX, recording: u32::MAX };
            let server = SERVER.map_or(null(), CStr::as_ptr);
            let (app, mut error) = (c"Tellycine".as_ptr(), 0);
            sound.stream = new(server, app, PLAYBACK, null(), name.as_ptr(), &spec, null(), &buffer, &mut error);
            if sound.stream.is_null() { Err(format!("PulseAudio won't play: {error}")) } else { Ok(sound) }
        }
    }

    /// Plays left and right samples in turn after what it already has, waiting until there's room.
    pub fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        // PulseAudio calls it a mistake to write nothing.
        if samples.is_empty() {
            return Ok(());
        }
        let mut error = 0;
        // SAFETY: the stream is open, and the samples last for the call.
        let done = unsafe { (self.write)(self.stream, samples.as_ptr().cast(), size_of_val(samples), &mut error) };
        if done < 0 { Err(format!("PulseAudio stopped: {error}")) } else { Ok(()) }
    }

    /// How long until what's written next will be heard.
    pub fn latency(&mut self) -> Duration {
        let mut error = 0;
        // SAFETY: the stream is open.
        let latency = unsafe { (self.latency)(self.stream, &mut error) };
        Duration::from_micros(if error == 0 { latency } else { 0 })
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        // SAFETY: the stream is open unless it's null, and freed once. What's left isn't played.
        unsafe {
            if !self.stream.is_null() {
                (self.flush)(self.stream, null_mut());
                (self.free)(self.stream);
            }
        }
    }
}
