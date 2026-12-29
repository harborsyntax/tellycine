//! Calls to the TV's own services over its message bus, through LG's `libhelpers`.

use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};

type Callback = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int;

/// `HContext` in LG's library.
#[repr(C)]
struct Context {
    callback: Callback,
    userdata: *mut c_void,
    unknown: *mut c_void,
    multiple: c_int,
    public: c_int,
    token: c_ulong,
}

/// What a call needs until its answer comes. The library hands back the pointer it was given, so the
/// context comes first.
#[repr(C)]
struct Call {
    context: Context,
    message: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    answer: Box<dyn FnMut(String) + Send>,
}

pub struct Luna {
    call: unsafe extern "C" fn(*const c_char, *const c_char, *mut Context) -> c_int,
    unregister: unsafe extern "C" fn(*mut Context) -> c_int,
    message: unsafe extern "C" fn(*mut c_void) -> *const c_char,
}

/// Answers that keep coming, until `Luna::end`.
pub struct Subscription(*mut Call);

unsafe extern "C" fn answered(_bus: *mut c_void, message: *mut c_void, call: *mut c_void) -> c_int {
    let call = call.cast::<Call>();
    // SAFETY: `call` is the box `send` gave the library. A single call is answered once, on the
    // library's thread, and is freed here; a subscription's box is never freed.
    unsafe {
        let text = ((*call).message)(message);
        if !text.is_null() {
            ((*call).answer)(CStr::from_ptr(text).to_string_lossy().into_owned());
        }
        if (*call).context.multiple == 0 {
            drop(Box::from_raw(call));
        }
    }
    1
}

impl Luna {
    pub fn open() -> Result<Luna, String> {
        // SAFETY: the library is LG's and stays loaded, and each function has the type its header gives.
        unsafe {
            let library = libc::dlopen(c"libhelpers.so.2".as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return Err("this isn't a webOS TV: no libhelpers".into());
            }
            let find = |name: &CStr| {
                let function = libc::dlsym(library, name.as_ptr());
                if function.is_null() { Err(format!("libhelpers has no {name:?}")) } else { Ok(function) }
            };
            Ok(Luna {
                call: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*const c_char, *const c_char, *mut Context) -> c_int,
                >(find(c"HLunaServiceCall")?),
                unregister: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut Context) -> c_int>(find(
                    c"HUnregisterServiceCallback",
                )?),
                message: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void) -> *const c_char>(find(
                    c"HLunaServiceMessage",
                )?),
            })
        }
    }

    fn send(
        &self,
        address: &str,
        payload: &str,
        multiple: bool,
        answer: Box<dyn FnMut(String) + Send>,
    ) -> Result<*mut Call, String> {
        let (to, body) =
            (CString::new(address).map_err(|e| e.to_string())?, CString::new(payload).map_err(|e| e.to_string())?);
        let context = Context {
            callback: answered,
            userdata: std::ptr::null_mut(),
            unknown: std::ptr::null_mut(),
            multiple: multiple.into(),
            public: 1,
            token: 0,
        };
        let call = Box::into_raw(Box::new(Call { context, message: self.message, answer }));
        // SAFETY: both strings outlive the call, which copies them, and `call` lives until it's answered.
        let result = unsafe { (self.call)(to.as_ptr(), body.as_ptr(), call.cast()) };
        if result != 0 {
            // SAFETY: a call that wasn't sent is never answered, so the box is still ours.
            drop(unsafe { Box::from_raw(call) });
            return Err(format!("{address} refused the call ({result})"));
        }
        Ok(call)
    }

    /// One call with one answer, which arrives on another thread.
    pub fn call(
        &self,
        address: &str,
        payload: &str,
        answer: impl FnMut(String) + Send + 'static,
    ) -> Result<(), String> {
        self.send(address, payload, false, Box::new(answer)).map(|_| ())
    }

    /// A call whose answers keep coming, each on another thread.
    pub fn subscribe(
        &self,
        address: &str,
        payload: &str,
        answer: impl FnMut(String) + Send + 'static,
    ) -> Result<Subscription, String> {
        self.send(address, payload, true, Box::new(answer)).map(Subscription)
    }

    /// Stops a subscription. An answer may be arriving on the library's thread at this moment, so
    /// what it uses is deliberately left in memory: about 100 bytes a time.
    pub fn end(&self, subscription: Subscription) {
        // SAFETY: the context is one the library was given, and is never freed.
        unsafe { (self.unregister)(subscription.0.cast()) };
    }
}
