//! Decodes sound with the copy of FFmpeg's libavcodec that the TV comes with, for sound the app plays
//! itself. The library is only ever loaded from the TV, and nothing of it is in the app.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::null_mut;

/// The TV's, then those of a PC, where the few parts used here are the same.
const CODECS: [&CStr; 4] = [c"libavcodec.so.58", c"libavcodec.so.59", c"libavcodec.so.60", c"libavcodec.so.61"];
const UTILS: [&CStr; 4] = [c"libavutil.so.56", c"libavutil.so.57", c"libavutil.so.58", c"libavutil.so.59"];

/// The start of FFmpeg's `AVPacket`. The library makes it, as it has more after this.
#[repr(C)]
struct Packet {
    buffer: *mut c_void,
    pts: i64,
    dts: i64,
    data: *mut u8,
    size: c_int,
}

/// The start of its `AVFrame`, the same way.
#[repr(C)]
struct Frame {
    data: [*mut u8; 8],
    line: [c_int; 8],
    all: *mut *mut u8,
    width: c_int,
    height: c_int,
    samples: c_int,
    format: c_int,
}

/// And of its `AVCodec` and `AVCodecParserContext`, which are only read.
#[repr(C)]
struct Codec {
    name: *const c_char,
    long_name: *const c_char,
    kind: c_int,
    id: c_int,
}

#[repr(C)]
struct Parser {
    private: *mut c_void,
    parser: *const c_void,
    offsets: [i64; 3],
    kind: c_int,
    repeat: c_int,
    pts: i64,
}

/// What it calls having no time (`AV_NOPTS_VALUE`).
const NO_TIME: i64 = i64::MIN;
/// How much room the parser wants after the data (`AV_INPUT_BUFFER_PADDING_SIZE`).
const PADDING: usize = 64;

/// What its decoders for AAC and Dolby give: a row of floats for each speaker (`AV_SAMPLE_FMT_FLTP`).
const FLOATS: c_int = 8;

type Parse =
    unsafe extern "C" fn(*mut Parser, *mut c_void, *mut *mut u8, *mut c_int, *const u8, c_int, i64, i64, i64) -> c_int;

struct Functions {
    parse: Parse,
    send: unsafe extern "C" fn(*mut c_void, *const Packet) -> c_int,
    receive: unsafe extern "C" fn(*mut c_void, *mut Frame) -> c_int,
    fill: unsafe extern "C" fn(*mut Packet, c_int) -> c_int,
    empty: unsafe extern "C" fn(*mut Packet),
    close_parser: unsafe extern "C" fn(*mut Parser),
    free_context: unsafe extern "C" fn(*mut *mut c_void),
    free_packet: unsafe extern "C" fn(*mut *mut Packet),
    free_frame: unsafe extern "C" fn(*mut *mut Frame),
}

pub struct Decoder {
    context: *mut c_void,
    parser: *mut Parser,
    packet: *mut Packet,
    frame: *mut Frame,
    functions: Functions,
    /// What's being parsed, with room after it.
    padded: Vec<u8>,
}

// SAFETY: it's only used from one thread at a time, as `&mut self` ensures, and isn't tied to any.
unsafe impl Send for Decoder {}

fn library(names: &[&CStr]) -> Result<*mut c_void, String> {
    // SAFETY: loading a library by name. It stays loaded.
    let mut found = names.iter().map(|name| unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) });
    found.find(|library| !library.is_null()).ok_or_else(|| format!("there's no {:?}", names[0]))
}

impl Decoder {
    /// `name` is FFmpeg's name for the codec.
    // Each function's type is given by what it's put in.
    #[expect(clippy::missing_transmute_annotations)]
    pub fn new(name: &CStr) -> Result<Decoder, String> {
        // SAFETY: the types are those of FFmpeg's headers, which these versions share.
        unsafe {
            let (codecs, utils) = (library(&CODECS)?, library(&UTILS)?);
            let find = |library, name: &CStr| {
                let function = libc::dlsym(library, name.as_ptr());
                if function.is_null() { Err(format!("the sound library has no {name:?}")) } else { Ok(function) }
            };
            macro_rules! function {
                ($library:expr, $name:literal) => {
                    std::mem::transmute::<*mut c_void, _>(find($library, $name)?)
                };
            }
            let by_name: unsafe extern "C" fn(*const c_char) -> *const Codec =
                function!(codecs, c"avcodec_find_decoder_by_name");
            let new_context: unsafe extern "C" fn(*const Codec) -> *mut c_void =
                function!(codecs, c"avcodec_alloc_context3");
            let open: unsafe extern "C" fn(*mut c_void, *const Codec, *mut c_void) -> c_int =
                function!(codecs, c"avcodec_open2");
            let new_packet: unsafe extern "C" fn() -> *mut Packet = function!(codecs, c"av_packet_alloc");
            let new_frame: unsafe extern "C" fn() -> *mut Frame = function!(utils, c"av_frame_alloc");
            let new_parser: unsafe extern "C" fn(c_int) -> *mut Parser = function!(codecs, c"av_parser_init");
            let functions = Functions {
                parse: function!(codecs, c"av_parser_parse2"),
                close_parser: function!(codecs, c"av_parser_close"),
                send: function!(codecs, c"avcodec_send_packet"),
                receive: function!(codecs, c"avcodec_receive_frame"),
                fill: function!(codecs, c"av_new_packet"),
                empty: function!(codecs, c"av_packet_unref"),
                free_context: function!(codecs, c"avcodec_free_context"),
                free_packet: function!(codecs, c"av_packet_free"),
                free_frame: function!(utils, c"av_frame_free"),
            };
            let codec = by_name(name.as_ptr());
            if codec.is_null() {
                return Err(format!("the sound library can't decode {name:?}"));
            }
            // Dropping it frees whatever there is, if something's missing.
            let decoder = Decoder {
                context: new_context(codec),
                parser: new_parser((*codec).id),
                packet: new_packet(),
                frame: new_frame(),
                functions,
                padded: Vec::new(),
            };
            let made = [decoder.context, decoder.parser.cast(), decoder.packet.cast(), decoder.frame.cast()];
            if made.contains(&null_mut()) {
                return Err("there's no memory for a sound decoder".into());
            }
            match open(decoder.context, codec, null_mut()) {
                0.. => Ok(decoder),
                error => Err(format!("the sound decoder didn't open: {error}")),
            }
        }
    }

    /// Decodes the next of a track, which is cut into frames first. `each` gets every stretch that comes out,
    /// with a row for each speaker, and its time if it's the first that started in data with this time.
    pub fn decode(
        &mut self,
        time: i64,
        data: &[u8],
        mut each: impl FnMut(Option<i64>, &[&[f32]]),
    ) -> Result<(), String> {
        let mut padded = std::mem::take(&mut self.padded);
        padded.clear();
        padded.extend_from_slice(data);
        padded.resize(data.len() + PADDING, 0);
        let (mut at, mut time, mut result) = (0, time, Ok(()));
        while at < data.len() {
            let (mut frame, mut size) = (null_mut(), 0);
            let left = (data.len() - at) as c_int;
            // SAFETY: the parser and context are the library's own, and there's room after the data. The frame
            // it finds is in that or in the parser's own memory, until it's called again.
            let used = unsafe {
                let from = padded.as_ptr().add(at);
                let (parser, context) = (self.parser, self.context);
                (self.functions.parse)(parser, context, &mut frame, &mut size, from, left, time, NO_TIME, 0)
            };
            time = NO_TIME;
            at += used.max(0) as usize;
            if size > 0 && !frame.is_null() {
                // SAFETY: as above.
                let (frame, time) = unsafe { (std::slice::from_raw_parts(frame, size as usize), (*self.parser).pts) };
                result = result.and(self.decode_frame(frame, (time != NO_TIME).then_some(time), &mut each));
            } else if used <= 0 {
                break;
            }
        }
        self.padded = padded;
        result
    }

    fn decode_frame(
        &mut self,
        data: &[u8],
        mut time: Option<i64>,
        each: &mut impl FnMut(Option<i64>, &[&[f32]]),
    ) -> Result<(), String> {
        let functions = &self.functions;
        // SAFETY: the packet and frame are the library's own. The packet is given room for the data, and a
        // frame's rows are as long as it says until it's asked for the next.
        unsafe {
            if (functions.fill)(self.packet, data.len() as c_int) < 0 {
                return Err("there's no memory for sound".into());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), (*self.packet).data, data.len());
            let sent = (functions.send)(self.context, self.packet);
            (functions.empty)(self.packet);
            while (functions.receive)(self.context, self.frame) >= 0 {
                let frame = &*self.frame;
                if frame.format != FLOATS {
                    return Err(format!("sound came out in a form that isn't expected: {}", frame.format));
                }
                let there = frame.data.iter().take_while(|row| !row.is_null());
                let rows = there.map(|row| std::slice::from_raw_parts(row.cast::<f32>(), frame.samples as usize));
                each(time.take(), &rows.collect::<Vec<_>>());
            }
            if sent < 0 { Err(format!("sound that can't be decoded: {sent}")) } else { Ok(()) }
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: each was made by the library, is freed once, and may be null.
        unsafe {
            (self.functions.close_parser)(self.parser);
            (self.functions.free_context)(&mut self.context);
            (self.functions.free_packet)(&mut self.packet);
            (self.functions.free_frame)(&mut self.frame);
        }
    }
}
