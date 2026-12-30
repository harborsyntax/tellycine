//! LG's Starfish player, which takes video and sound straight from the app and decodes them with the
//! TV's hardware. It's a C++ class with no C interface or documentation, so its functions are looked
//! up by their C++ names and called with the object first, as C++ does.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

const LIBRARY: &CStr = c"libplayerAPIs.so.1";
/// Room for the object. The webOS SDK's header allows a little over 4 KB, and says 300 bytes is the
/// most it's known to need.
const OBJECT: usize = 8192;

/// What the player says, by its number for each kind of news.
pub enum Event<'a> {
    Loaded,
    Playing,
    /// The time of the picture on screen, in nanoseconds, a few times a second.
    At(i64),
    /// This many pictures have been shown since it last said.
    Shown(usize),
    /// How full its buffers are, many times a second.
    Buffer,
    /// This many were thrown away to keep time.
    Dropped(usize),
    Failed(String),
    Other {
        kind: i32,
        number: i64,
        text: &'a str,
    },
}

pub enum Fed {
    Taken,
    Full,
    Refused(String),
}

type Callback = unsafe extern "C" fn(c_int, i64, *const c_char, *mut c_void);
type Listener = Box<dyn Fn(Event) + Send + Sync>;

struct Functions {
    destroy: unsafe extern "C" fn(*mut c_void),
    foreground: unsafe extern "C" fn(*mut c_void) -> bool,
    load: unsafe extern "C" fn(*mut c_void, *const c_char, Callback, *mut c_void) -> bool,
    play: unsafe extern "C" fn(*mut c_void) -> bool,
    feed: unsafe extern "C" fn(*mut CppString, *mut c_void, *const c_char),
    hdr: unsafe extern "C" fn(*mut c_void, *const c_char) -> bool,
    volume: unsafe extern "C" fn(*mut c_void, *const c_char) -> bool,
    unload: unsafe extern "C" fn(*mut c_void) -> bool,
}

/// A `std::string` as the TV's C++ library lays it out: where the text is, its length, and room for
/// short ones.
#[repr(C)]
struct CppString {
    text: *mut c_char,
    length: usize,
    short: [u8; 16],
}

pub struct Starfish {
    object: Box<[u128]>,
    functions: Functions,
    /// What the player's events go to. It has to stay put while the player can call it.
    listener: Option<Box<Listener>>,
    loaded: bool,
}

// SAFETY: the player has its own threads and is called from one thread at a time, as `&mut self`
// and moving it whole ensure.
unsafe impl Send for Starfish {}

unsafe extern "C" fn heard(kind: c_int, number: i64, text: *const c_char, listener: *mut c_void) {
    // SAFETY: the listener outlives the player, and the text, if any, is a C string for this call.
    let (listener, text) = unsafe {
        let text = if text.is_null() { Default::default() } else { CStr::from_ptr(text).to_string_lossy() };
        (&*listener.cast::<Listener>(), text)
    };
    listener(match kind {
        0x00 => Event::At(number),
        0x12 | 0x13 => Event::Failed(format!("the TV's decoder failed: {number} {text}")),
        0x16 => Event::Loaded,
        0x1A => Event::Playing,
        0x2C..=0x2E => Event::Buffer,
        0x30 => Event::Dropped(number.max(0) as usize),
        0x31 => Event::Shown(number.max(0) as usize),
        _ => Event::Other { kind, number, text: &text },
    });
}

fn text(s: &str) -> CString {
    CString::new(s.replace('\0', "")).expect("the zeros are gone")
}

impl Starfish {
    // Each function's type is given by the field it's put in.
    #[expect(clippy::missing_transmute_annotations)]
    pub fn new() -> Result<Starfish, String> {
        // SAFETY: the library is LG's and stays loaded. The types are those of the SDK's header,
        // and the object is zeroed, aligned and larger than the class before it's constructed.
        unsafe {
            let library = libc::dlopen(LIBRARY.as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return Err("this TV has no Starfish player".into());
            }
            let find = |name: &CStr| {
                let function = libc::dlsym(library, name.as_ptr());
                if function.is_null() { Err(format!("this TV's player has no {name:?}")) } else { Ok(function) }
            };
            macro_rules! function {
                ($name:literal) => {
                    std::mem::transmute::<*mut c_void, _>(find($name)?)
                };
            }
            let create: unsafe extern "C" fn(*mut c_void, *const c_char) = function!(c"_ZN17StarfishMediaAPIsC1EPKc");
            let functions = Functions {
                destroy: function!(c"_ZN17StarfishMediaAPIsD1Ev"),
                foreground: function!(c"_ZN17StarfishMediaAPIs16notifyForegroundEv"),
                load: function!(c"_ZN17StarfishMediaAPIs4LoadEPKcPFvixS1_PvES2_"),
                play: function!(c"_ZN17StarfishMediaAPIs4PlayEv"),
                feed: function!(c"_ZN17StarfishMediaAPIs4FeedB5cxx11EPKc"),
                hdr: function!(c"_ZN17StarfishMediaAPIs10setHdrInfoEPKc"),
                volume: function!(c"_ZN17StarfishMediaAPIs9setVolumeEPKc"),
                unload: function!(c"_ZN17StarfishMediaAPIs6UnloadEv"),
            };
            let mut object = vec![0u128; OBJECT / size_of::<u128>()].into_boxed_slice();
            create(object.as_mut_ptr().cast(), std::ptr::null());
            Ok(Starfish { object, functions, listener: None, loaded: false })
        }
    }

    fn this(&mut self) -> *mut c_void {
        self.object.as_mut_ptr().cast()
    }

    /// Sets the decoder up from LG's JSON. `listener` is called on the player's own threads.
    pub fn load(&mut self, payload: &str, listener: impl Fn(Event) + Send + Sync + 'static) -> Result<(), String> {
        let listener: Box<Listener> = Box::new(Box::new(listener));
        let to = (&raw const *listener).cast_mut().cast::<c_void>();
        self.listener = Some(listener);
        let (this, payload) = (self.this(), text(payload));
        // SAFETY: the object is constructed, and the listener is kept until after it's destroyed.
        unsafe {
            (self.functions.foreground)(this);
            self.loaded = true;
            if !(self.functions.load)(this, payload.as_ptr(), heard, to) {
                return Err("the TV's decoder refused the stream".into());
            }
        }
        Ok(())
    }

    pub fn play(&mut self) -> bool {
        // SAFETY: the object is constructed.
        unsafe { (self.functions.play)(self.this()) }
    }

    pub fn set_hdr(&mut self, payload: &str) -> bool {
        let (this, payload) = (self.this(), text(payload));
        // SAFETY: the object is constructed, and the player copies the text.
        unsafe { (self.functions.hdr)(this, payload.as_ptr()) }
    }

    /// How loud this one is among whatever else is playing, from 0 to 100.
    pub fn set_volume(&mut self, volume: u8) -> bool {
        let payload = format!(r#"{{"volume":{volume},"ease":{{"duration":0,"type":"Linear"}}}}"#);
        let (this, payload) = (self.this(), text(&payload));
        // SAFETY: the object is constructed, and the player copies the text.
        unsafe { (self.functions.volume)(this, payload.as_ptr()) }
    }

    /// Gives the player one picture or stretch of sound. `kind` is 1 for video and 2 for sound, and
    /// `time` is in nanoseconds.
    pub fn feed(&mut self, kind: u8, time: i64, data: &[u8]) -> Fed {
        let payload = text(&format!(
            "{{\"bufferAddr\":\"{:p}\",\"bufferSize\":{},\"pts\":{time},\"esData\":{kind}}}",
            data.as_ptr(),
            data.len()
        ));
        let mut answer = CppString { text: std::ptr::null_mut(), length: 0, short: [0; 16] };
        let this = self.this();
        // SAFETY: the player copies the data before returning. C++ returns a string by filling in one
        // whose address comes before the object's. Text too long for its own room was allocated
        // with malloc, as C++'s own allocator does here, and is freed once.
        let answer = unsafe {
            (self.functions.feed)(&mut answer, this, payload.as_ptr());
            if answer.text.is_null() {
                return Fed::Refused("no answer".into());
            }
            let said = std::slice::from_raw_parts(answer.text.cast::<u8>(), answer.length);
            let said = String::from_utf8_lossy(said).into_owned();
            if !std::ptr::eq(answer.text.cast::<u8>(), answer.short.as_ptr()) {
                libc::free(answer.text.cast());
            }
            said
        };
        if answer.contains("Ok") {
            Fed::Taken
        } else if answer.contains("BufferFull") {
            Fed::Full
        } else {
            Fed::Refused(answer)
        }
    }

    pub fn unload(&mut self) {
        if std::mem::take(&mut self.loaded) {
            // SAFETY: the object is constructed and loaded.
            unsafe { (self.functions.unload)(self.this()) };
        }
    }
}

impl Drop for Starfish {
    fn drop(&mut self) {
        self.unload();
        // SAFETY: the object is constructed, and destroyed only here. Its listener is freed after.
        unsafe { (self.functions.destroy)(self.this()) }
    }
}
