//! The app's full-screen window, drawn with OpenGL ES over the TV's video, and the events it gets.

use crate::gl::Gl;
use crate::keys::Key;
use crate::sdl;
use std::ffi::{CStr, CString, c_int, c_void};
use std::marker::PhantomData;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    KeyDown {
        key: Key,
        scancode: i32,
        repeat: bool,
    },
    KeyUp {
        key: Key,
        scancode: i32,
    },
    PointerMoved {
        x: i32,
        y: i32,
    },
    PointerButton {
        button: u8,
        down: bool,
        x: i32,
        y: i32,
    },
    Wheel {
        y: i32,
    },
    /// The window has a new size, or has to be drawn again.
    Redraw,
    /// SDL's other window events, by number: shown, hidden, focus gained and so on.
    Window(u8),
    /// The TV is putting the app in the background or bringing it back, by SDL's number.
    Lifecycle(u32),
    Quit,
}

pub struct Window {
    window: *mut c_void,
    context: *mut c_void,
    pub gl: Gl,
    /// SDL's window and OpenGL calls belong to the thread that opened it.
    _this_thread: PhantomData<*const ()>,
}

/// A window for the TV's players to show video in. See `Window::open_video`.
pub struct VideoWindow {
    id: CString,
}

impl VideoWindow {
    pub fn id(&self) -> String {
        self.id.to_string_lossy().into_owned()
    }
}

fn error(what: &str) -> String {
    // SAFETY: SDL_GetError always returns a C string.
    format!("{what}: {}", unsafe { CStr::from_ptr(sdl::SDL_GetError()) }.to_string_lossy())
}

fn hint(name: &str, value: &str) {
    let (name, value) = (CString::new(name).unwrap(), CString::new(value).unwrap());
    // SAFETY: both are C strings, which SDL copies.
    unsafe { sdl::SDL_SetHint(name.as_ptr(), value.as_ptr()) };
}

impl Window {
    /// Opens the window. Pixels left transparent show the video behind it.
    pub fn open(title: &str, width: i32, height: i32) -> Result<Window, String> {
        // Back and Guide come to the app rather than the TV, and so does Exit, which is a held Back.
        // Home stays the TV's, so there's always a way out.
        hint("SDL_WEBOS_ACCESS_POLICY_KEYS_BACK", "true");
        hint("SDL_WEBOS_ACCESS_POLICY_KEYS_EXIT", "true");
        hint("SDL_WEBOS_ACCESS_POLICY_KEYS_GUIDE", "true");
        let title = CString::new(title).map_err(|e| e.to_string())?;
        // SAFETY: plain SDL calls in the order it asks for, each checked before the next.
        unsafe {
            if sdl::SDL_Init(sdl::INIT_VIDEO) != 0 {
                return Err(error("SDL didn't start"));
            }
            for (attribute, value) in [
                (sdl::GL_CONTEXT_PROFILE_MASK, sdl::GL_CONTEXT_PROFILE_ES),
                (sdl::GL_CONTEXT_MAJOR_VERSION, 2),
                (sdl::GL_CONTEXT_MINOR_VERSION, 0),
                (sdl::GL_RED_SIZE, 8),
                (sdl::GL_GREEN_SIZE, 8),
                (sdl::GL_BLUE_SIZE, 8),
                // Without this the window has no transparency, and hides the video.
                (sdl::GL_ALPHA_SIZE, 8),
            ] {
                sdl::SDL_GL_SetAttribute(attribute, value);
            }
            let fullscreen = if cfg!(target_arch = "arm") { sdl::WINDOW_FULLSCREEN } else { 0 };
            let window = sdl::SDL_CreateWindow(
                title.as_ptr(),
                sdl::WINDOWPOS_UNDEFINED,
                sdl::WINDOWPOS_UNDEFINED,
                width,
                height,
                sdl::WINDOW_OPENGL | fullscreen,
            );
            if window.is_null() {
                let e = error("The window didn't open");
                sdl::SDL_Quit();
                return Err(e);
            }
            let context = sdl::SDL_GL_CreateContext(window);
            if context.is_null() {
                let e = error("OpenGL ES didn't start");
                sdl::SDL_DestroyWindow(window);
                sdl::SDL_Quit();
                return Err(e);
            }
            sdl::SDL_GL_SetSwapInterval(1);
            let gl = match Gl::load(|name| sdl::SDL_GL_GetProcAddress(name.as_ptr())) {
                Ok(gl) => gl,
                Err(e) => {
                    sdl::SDL_GL_DeleteContext(context);
                    sdl::SDL_DestroyWindow(window);
                    sdl::SDL_Quit();
                    return Err(e);
                }
            };
            Ok(Window { window, context, gl, _this_thread: PhantomData })
        }
    }

    /// The size to draw at, in pixels.
    pub fn size(&self) -> (i32, i32) {
        let (mut w, mut h) = (0, 0);
        // SAFETY: the window is open.
        unsafe { sdl::SDL_GL_GetDrawableSize(self.window, &mut w, &mut h) };
        (w, h)
    }

    /// Shows what's been drawn, waiting for the screen's next refresh.
    pub fn swap(&self) {
        // SAFETY: the window is open.
        unsafe { sdl::SDL_GL_SwapWindow(self.window) }
    }

    pub fn alpha_bits(&self) -> i32 {
        let mut bits: c_int = 0;
        // SAFETY: there's a current context.
        unsafe { sdl::SDL_GL_GetAttribute(sdl::GL_ALPHA_SIZE, &mut bits) };
        bits
    }

    pub fn swap_interval(&self) -> i32 {
        // SAFETY: there's a current context.
        unsafe { sdl::SDL_GL_GetSwapInterval() }
    }

    pub fn driver(&self) -> String {
        // SAFETY: returns null or a C string.
        unsafe {
            let s = sdl::SDL_GetCurrentVideoDriver();
            if s.is_null() { "none".into() } else { CStr::from_ptr(s).to_string_lossy().into_owned() }
        }
    }

    /// The panel's own resolution and refresh rate, where the TV says.
    #[cfg(target_arch = "arm")]
    pub fn panel(&self) -> (Option<(i32, i32)>, Option<i32>) {
        let (mut w, mut h, mut rate) = (0, 0, 0);
        // SAFETY: each fills in the numbers it's given.
        unsafe {
            let size = (sdl::SDL_webOSGetPanelResolution(&mut w, &mut h) != 0).then_some((w, h));
            let rate = (sdl::SDL_webOSGetRefreshRate(&mut rate) != 0).then_some(rate);
            (size, rate)
        }
    }

    #[cfg(not(target_arch = "arm"))]
    pub fn panel(&self) -> (Option<(i32, i32)>, Option<i32>) {
        (None, None)
    }

    /// Opens a window for video, behind this one, and gives the name the TV's players know it by.
    #[cfg(target_arch = "arm")]
    pub fn open_video(&self) -> Result<VideoWindow, String> {
        // SAFETY: the window is open. The name returned lasts until the video window closes.
        unsafe {
            let id = sdl::SDL_webOSCreateExportedWindow(0);
            if id.is_null() {
                return Err(error("The video window didn't open"));
            }
            Ok(VideoWindow { id: CStr::from_ptr(id).to_owned() })
        }
    }

    /// Shows the whole of a picture of size `from` in the area `to` of this window.
    #[cfg(target_arch = "arm")]
    pub fn place_video(&self, video: &VideoWindow, from: (i32, i32), to: [i32; 4]) -> Result<(), String> {
        let mut from = sdl::Rect { x: 0, y: 0, w: from.0, h: from.1 };
        let mut to = sdl::Rect { x: to[0], y: to[1], w: to[2], h: to[3] };
        // SAFETY: the name is a C string, and SDL only reads the areas.
        if unsafe { sdl::SDL_webOSSetExportedWindow(video.id.as_ptr(), &mut from, &mut to) } == 0 {
            return Err(error("The video window didn't move"));
        }
        Ok(())
    }

    #[cfg(target_arch = "arm")]
    pub fn close_video(&self, video: VideoWindow) {
        // SAFETY: the video window is open, and taking it by value means it's closed once.
        unsafe { sdl::SDL_webOSDestroyExportedWindow(video.id.as_ptr()) }
    }

    #[cfg(not(target_arch = "arm"))]
    pub fn open_video(&self) -> Result<VideoWindow, String> {
        Err("Video needs a TV".into())
    }

    #[cfg(not(target_arch = "arm"))]
    pub fn place_video(&self, _: &VideoWindow, _: (i32, i32), _: [i32; 4]) -> Result<(), String> {
        Err("Video needs a TV".into())
    }

    #[cfg(not(target_arch = "arm"))]
    pub fn close_video(&self, _: VideoWindow) {}

    /// The next event, waiting up to `wait` for one.
    pub fn next_event(&self, wait: Duration) -> Option<Event> {
        let mut event = sdl::Event { size: [0; 8] };
        loop {
            // SAFETY: SDL fills in the event, and its first field says which part of the union it is.
            unsafe {
                let got = if wait.is_zero() {
                    sdl::SDL_PollEvent(&mut event)
                } else {
                    sdl::SDL_WaitEventTimeout(&mut event, wait.as_millis() as c_int)
                };
                if got == 0 {
                    return None;
                }
                if let Some(event) = translate(&event) {
                    return Some(event);
                }
            }
        }
    }
}

/// # Safety
/// `event` must be one SDL filled in.
unsafe fn translate(event: &sdl::Event) -> Option<Event> {
    unsafe {
        Some(match event.kind {
            sdl::QUIT => Event::Quit,
            kind @ sdl::APP_FIRST..=sdl::APP_LAST => Event::Lifecycle(kind),
            sdl::WINDOWEVENT => match event.window.event {
                sdl::WINDOWEVENT_EXPOSED | sdl::WINDOWEVENT_SIZE_CHANGED => Event::Redraw,
                other => Event::Window(other),
            },
            sdl::KEYDOWN => Event::KeyDown {
                key: Key::from_scancode(event.key.scancode),
                scancode: event.key.scancode,
                repeat: event.key.repeat != 0,
            },
            sdl::KEYUP => Event::KeyUp { key: Key::from_scancode(event.key.scancode), scancode: event.key.scancode },
            sdl::MOUSEMOTION => Event::PointerMoved { x: event.motion.x, y: event.motion.y },
            kind @ (sdl::MOUSEBUTTONDOWN | sdl::MOUSEBUTTONUP) => Event::PointerButton {
                button: event.button.button,
                down: kind == sdl::MOUSEBUTTONDOWN,
                x: event.button.x,
                y: event.button.y,
            },
            sdl::MOUSEWHEEL => Event::Wheel { y: event.wheel.y },
            _ => return None,
        })
    }
}

/// SDL's name for a key, or nothing if it has none.
pub fn key_name(scancode: i32) -> String {
    // SAFETY: always returns a C string, empty for a key without a name.
    unsafe { CStr::from_ptr(sdl::SDL_GetScancodeName(scancode)) }.to_string_lossy().into_owned()
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: both were opened by `open`, and nothing else frees them.
        unsafe {
            sdl::SDL_GL_DeleteContext(self.context);
            sdl::SDL_DestroyWindow(self.window);
            sdl::SDL_Quit();
        }
    }
}
