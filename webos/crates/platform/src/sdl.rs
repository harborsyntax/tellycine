//! The parts of SDL2 the app uses, declared by hand: the Rust bindings know nothing of the webOS
//! build's keys and functions.

use std::ffi::{c_char, c_int, c_void};

pub const INIT_VIDEO: u32 = 0x20;
pub const WINDOW_FULLSCREEN: u32 = 0x1;
pub const WINDOW_OPENGL: u32 = 0x2;
pub const WINDOWPOS_UNDEFINED: c_int = 0x1FFF_0000;

pub const GL_RED_SIZE: c_int = 0;
pub const GL_GREEN_SIZE: c_int = 1;
pub const GL_BLUE_SIZE: c_int = 2;
pub const GL_ALPHA_SIZE: c_int = 3;
pub const GL_CONTEXT_MAJOR_VERSION: c_int = 17;
pub const GL_CONTEXT_MINOR_VERSION: c_int = 18;
pub const GL_CONTEXT_PROFILE_MASK: c_int = 21;
pub const GL_CONTEXT_PROFILE_ES: c_int = 4;

pub const QUIT: u32 = 0x100;
pub const APP_FIRST: u32 = 0x101;
pub const APP_LAST: u32 = 0x106;
pub const WINDOWEVENT: u32 = 0x200;
pub const WINDOWEVENT_EXPOSED: u8 = 3;
pub const WINDOWEVENT_SIZE_CHANGED: u8 = 6;
pub const KEYDOWN: u32 = 0x300;
pub const KEYUP: u32 = 0x301;
pub const MOUSEMOTION: u32 = 0x400;
pub const MOUSEBUTTONDOWN: u32 = 0x401;
pub const MOUSEBUTTONUP: u32 = 0x402;
pub const MOUSEWHEEL: u32 = 0x403;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KeyboardEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub state: u8,
    pub repeat: u8,
    pub padding: [u8; 2],
    pub scancode: c_int,
    pub sym: i32,
    pub modifiers: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MotionEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub which: u32,
    pub state: u32,
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ButtonEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub which: u32,
    pub button: u8,
    pub state: u8,
    pub clicks: u8,
    pub padding: u8,
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WheelEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub which: u32,
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WindowEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub event: u8,
    pub padding: [u8; 3],
    pub data1: i32,
    pub data2: i32,
}

#[cfg(target_arch = "arm")]
#[repr(C)]
pub struct Rect {
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
}

/// SDL's event union: 56 bytes, whose first field says which of the others it holds.
#[repr(C)]
pub union Event {
    pub kind: u32,
    pub key: KeyboardEvent,
    pub motion: MotionEvent,
    pub button: ButtonEvent,
    pub wheel: WheelEvent,
    pub window: WindowEvent,
    pub size: [u64; 8],
}

unsafe extern "C" {
    pub fn SDL_Init(flags: u32) -> c_int;
    pub fn SDL_Quit();
    pub fn SDL_GetError() -> *const c_char;
    pub fn SDL_SetHint(name: *const c_char, value: *const c_char) -> c_int;
    pub fn SDL_GetCurrentVideoDriver() -> *const c_char;
    pub fn SDL_CreateWindow(title: *const c_char, x: c_int, y: c_int, w: c_int, h: c_int, flags: u32) -> *mut c_void;
    pub fn SDL_DestroyWindow(window: *mut c_void);
    pub fn SDL_GL_SetAttribute(attribute: c_int, value: c_int) -> c_int;
    pub fn SDL_GL_GetAttribute(attribute: c_int, value: *mut c_int) -> c_int;
    pub fn SDL_GL_CreateContext(window: *mut c_void) -> *mut c_void;
    pub fn SDL_GL_DeleteContext(context: *mut c_void);
    pub fn SDL_GL_SetSwapInterval(interval: c_int) -> c_int;
    pub fn SDL_GL_GetSwapInterval() -> c_int;
    pub fn SDL_GL_SwapWindow(window: *mut c_void);
    pub fn SDL_GL_GetDrawableSize(window: *mut c_void, w: *mut c_int, h: *mut c_int);
    pub fn SDL_GL_GetProcAddress(name: *const c_char) -> *mut c_void;
    pub fn SDL_PollEvent(event: *mut Event) -> c_int;
    pub fn SDL_WaitEventTimeout(event: *mut Event, ms: c_int) -> c_int;
    pub fn SDL_GetScancodeName(scancode: c_int) -> *const c_char;
}

#[cfg(target_arch = "arm")]
unsafe extern "C" {
    pub fn SDL_webOSGetPanelResolution(w: *mut c_int, h: *mut c_int) -> c_int;
    pub fn SDL_webOSGetRefreshRate(rate: *mut c_int) -> c_int;
    pub fn SDL_webOSCreateExportedWindow(kind: c_int) -> *const c_char;
    pub fn SDL_webOSSetExportedWindow(id: *const c_char, from: *mut Rect, to: *mut Rect) -> c_int;
    pub fn SDL_webOSDestroyExportedWindow(id: *const c_char);
}
