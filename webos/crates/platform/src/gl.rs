//! OpenGL ES 2, found when the app starts rather than linked to.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};

pub const TRIANGLES: c_uint = 0x0004;
pub const ONE: c_uint = 1;
pub const ONE_MINUS_SRC_ALPHA: c_uint = 0x0303;
pub const BLEND: c_uint = 0x0BE2;
pub const TEXTURE_2D: c_uint = 0x0DE1;
pub const UNSIGNED_BYTE: c_uint = 0x1401;
pub const FLOAT: c_uint = 0x1406;
pub const ALPHA: c_uint = 0x1906;
pub const RGBA: c_uint = 0x1908;
pub const VENDOR: c_uint = 0x1F00;
pub const RENDERER: c_uint = 0x1F01;
pub const VERSION: c_uint = 0x1F02;
pub const NEAREST: c_int = 0x2600;
pub const TEXTURE_MAG_FILTER: c_uint = 0x2800;
pub const TEXTURE_MIN_FILTER: c_uint = 0x2801;
pub const UNPACK_ALIGNMENT: c_uint = 0x0CF5;
pub const COLOR_BUFFER_BIT: c_uint = 0x4000;
pub const FRAGMENT_SHADER: c_uint = 0x8B30;
pub const VERTEX_SHADER: c_uint = 0x8B31;
pub const COMPILE_STATUS: c_uint = 0x8B81;
pub const LINK_STATUS: c_uint = 0x8B82;

macro_rules! functions {
    ($($field:ident = $name:literal ( $($arg:ty),* ) $(-> $ret:ty)?;)*) => {
        /// The functions, valid while the window they were loaded with is open.
        pub struct Gl { $(pub $field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl Gl {
            /// `find` gives a function's address by name, or null.
            pub(crate) fn load(find: impl Fn(&CStr) -> *mut c_void) -> Result<Gl, String> {
                Ok(Gl { $($field: {
                    let name = CString::new($name).unwrap();
                    let address = find(&name);
                    if address.is_null() {
                        return Err(format!("OpenGL ES has no {}", $name));
                    }
                    // SAFETY: the address is this function's, whose signature OpenGL ES 2 fixes.
                    unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(address) }
                },)* })
            }
        }
    };
}

functions! {
    get_string = "glGetString"(c_uint) -> *const u8;
    viewport = "glViewport"(c_int, c_int, c_int, c_int);
    clear_color = "glClearColor"(f32, f32, f32, f32);
    clear = "glClear"(c_uint);
    enable = "glEnable"(c_uint);
    disable = "glDisable"(c_uint);
    blend_func = "glBlendFunc"(c_uint, c_uint);
    create_shader = "glCreateShader"(c_uint) -> c_uint;
    shader_source = "glShaderSource"(c_uint, c_int, *const *const c_char, *const c_int);
    compile_shader = "glCompileShader"(c_uint);
    get_shader_iv = "glGetShaderiv"(c_uint, c_uint, *mut c_int);
    get_shader_info_log = "glGetShaderInfoLog"(c_uint, c_int, *mut c_int, *mut c_char);
    create_program = "glCreateProgram"() -> c_uint;
    attach_shader = "glAttachShader"(c_uint, c_uint);
    bind_attrib_location = "glBindAttribLocation"(c_uint, c_uint, *const c_char);
    link_program = "glLinkProgram"(c_uint);
    get_program_iv = "glGetProgramiv"(c_uint, c_uint, *mut c_int);
    use_program = "glUseProgram"(c_uint);
    gen_textures = "glGenTextures"(c_int, *mut c_uint);
    bind_texture = "glBindTexture"(c_uint, c_uint);
    tex_parameter_i = "glTexParameteri"(c_uint, c_uint, c_int);
    pixel_store_i = "glPixelStorei"(c_uint, c_int);
    tex_image_2d = "glTexImage2D"(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
    tex_sub_image_2d = "glTexSubImage2D"(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
    enable_vertex_attrib_array = "glEnableVertexAttribArray"(c_uint);
    vertex_attrib_pointer = "glVertexAttribPointer"(c_uint, c_int, c_uint, u8, c_int, *const c_void);
    draw_arrays = "glDrawArrays"(c_uint, c_int, c_int);
}

impl Gl {
    pub fn text(&self, name: c_uint) -> String {
        // SAFETY: glGetString returns null or a C string that lives as long as the context.
        unsafe {
            let s = (self.get_string)(name);
            if s.is_null() { "?".into() } else { CStr::from_ptr(s.cast()).to_string_lossy().into_owned() }
        }
    }
}
