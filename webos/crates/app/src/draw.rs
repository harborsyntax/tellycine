//! Draws rectangles and plain text. A stand-in until the real interface: its letters are an 8×8
//! bitmap font, with no accents.

use font8x8::legacy::BASIC_LEGACY;
use platform::gl::{self, Gl};
use std::ffi::{CStr, c_uint, c_void};

/// Red, green, blue and opacity, from 0 to 1.
pub type Colour = [f32; 4];

const VERTEX: &CStr = c"
attribute vec2 position; attribute vec2 texel; attribute vec4 colour;
varying vec2 v_texel; varying vec4 v_colour;
void main() { v_texel = texel; v_colour = colour; gl_Position = vec4(position, 0.0, 1.0); }";
const FRAGMENT: &CStr = c"
precision mediump float;
varying vec2 v_texel; varying vec4 v_colour; uniform sampler2D atlas;
void main() { gl_FragColor = v_colour * texture2D(atlas, v_texel).a; }";

/// 128 characters in 16 columns and 8 rows, 8 pixels square each. Character 0 is made solid, for
/// rectangles.
const ATLAS: (usize, usize) = (128, 64);
const FLOATS: usize = 8;

/// The size everything is laid out for. It's stretched to the window's own, which the TV can change.
const LAYOUT: (f32, f32) = (1920.0, 1080.0);

pub struct Draw {
    vertices: Vec<f32>,
}

fn atlas() -> Vec<u8> {
    let mut pixels = vec![0; ATLAS.0 * ATLAS.1];
    for (c, glyph) in BASIC_LEGACY.iter().enumerate() {
        for (row, bits) in glyph.iter().enumerate() {
            for column in 0..8 {
                if c == 0 || bits & (1 << column) != 0 {
                    pixels[(c / 16 * 8 + row) * ATLAS.0 + c % 16 * 8 + column] = 255;
                }
            }
        }
    }
    pixels
}

fn shader(gl: &Gl, kind: c_uint, source: &CStr) -> Result<c_uint, String> {
    // SAFETY: the source is a C string, and the message buffer's size is passed with it.
    unsafe {
        let shader = (gl.create_shader)(kind);
        (gl.shader_source)(shader, 1, &source.as_ptr(), std::ptr::null());
        (gl.compile_shader)(shader);
        let mut ok = 0;
        (gl.get_shader_iv)(shader, gl::COMPILE_STATUS, &mut ok);
        if ok != 0 {
            return Ok(shader);
        }
        let mut message = [0u8; 512];
        (gl.get_shader_info_log)(shader, message.len() as i32, std::ptr::null_mut(), message.as_mut_ptr().cast());
        let message = CStr::from_bytes_until_nul(&message).map(|m| m.to_string_lossy().into_owned());
        Err(format!("a shader didn't compile: {}", message.unwrap_or_default()))
    }
}

impl Draw {
    pub fn new(gl: &Gl) -> Result<Draw, String> {
        let (vertex, fragment) = (shader(gl, gl::VERTEX_SHADER, VERTEX)?, shader(gl, gl::FRAGMENT_SHADER, FRAGMENT)?);
        let pixels = atlas();
        // SAFETY: names are C strings, and the texture's size matches its pixels.
        unsafe {
            let program = (gl.create_program)();
            (gl.attach_shader)(program, vertex);
            (gl.attach_shader)(program, fragment);
            for (i, name) in [c"position", c"texel", c"colour"].iter().enumerate() {
                (gl.bind_attrib_location)(program, i as c_uint, name.as_ptr());
            }
            (gl.link_program)(program);
            let mut ok = 0;
            (gl.get_program_iv)(program, gl::LINK_STATUS, &mut ok);
            if ok == 0 {
                return Err("the shaders didn't link".into());
            }
            (gl.use_program)(program);
            let mut texture = 0;
            (gl.gen_textures)(1, &mut texture);
            (gl.bind_texture)(gl::TEXTURE_2D, texture);
            (gl.tex_parameter_i)(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::NEAREST);
            (gl.tex_parameter_i)(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::NEAREST);
            (gl.pixel_store_i)(gl::UNPACK_ALIGNMENT, 1);
            (gl.tex_image_2d)(
                gl::TEXTURE_2D,
                0,
                gl::ALPHA as i32,
                ATLAS.0 as i32,
                ATLAS.1 as i32,
                0,
                gl::ALPHA,
                gl::UNSIGNED_BYTE,
                pixels.as_ptr().cast(),
            );
            (gl.blend_func)(gl::ONE, gl::ONE_MINUS_SRC_ALPHA);
        }
        Ok(Draw { vertices: Vec::new() })
    }

    fn quad(&mut self, [x, y, w, h]: [f32; 4], [u, v, uw, vh]: [f32; 4], [r, g, b, a]: Colour) {
        let place = |x: f32, y: f32| (x / LAYOUT.0 * 2.0 - 1.0, 1.0 - y / LAYOUT.1 * 2.0);
        // Colours are multiplied by their opacity, as the TV expects when it puts the window over
        // the video.
        let colour = [r * a, g * a, b * a, a];
        for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let (px, py) = place(x + w * cx, y + h * cy);
            self.vertices.extend([px, py, u + uw * cx, v + vh * cy]);
            self.vertices.extend(colour);
        }
    }

    pub fn rect(&mut self, area: [f32; 4], colour: Colour) {
        // The middle of the solid character.
        self.quad(area, [4.0 / ATLAS.0 as f32, 4.0 / ATLAS.1 as f32, 0.0, 0.0], colour);
    }

    /// Text with its top left at `x`, `y`, `scale` screen pixels to each of the font's.
    pub fn text(&mut self, x: f32, y: f32, scale: f32, colour: Colour, text: &str) {
        for (i, c) in text.chars().enumerate() {
            let c = if (' '..='~').contains(&c) { c as usize } else { '?' as usize };
            if c == ' ' as usize {
                continue;
            }
            let (w, h) = (ATLAS.0 as f32, ATLAS.1 as f32);
            let texels = [(c % 16 * 8) as f32 / w, (c / 16 * 8) as f32 / h, 8.0 / w, 8.0 / h];
            self.quad([x + i as f32 * 8.0 * scale, y, 8.0 * scale, 8.0 * scale], texels, colour);
        }
    }

    /// Clears the window to transparent and draws everything added since the last frame.
    pub fn finish(&mut self, gl: &Gl, (width, height): (i32, i32)) {
        let stride = (FLOATS * size_of::<f32>()) as i32;
        // SAFETY: the pointers are into `vertices`, which outlives the draw, and the count is its own.
        unsafe {
            (gl.viewport)(0, 0, width, height);
            (gl.clear_color)(0.0, 0.0, 0.0, 0.0);
            (gl.clear)(gl::COLOR_BUFFER_BIT);
            (gl.enable)(gl::BLEND);
            for (i, (count, offset)) in [(2, 0), (2, 2), (4, 4)].into_iter().enumerate() {
                (gl.enable_vertex_attrib_array)(i as c_uint);
                let start = self.vertices.as_ptr().add(offset).cast::<c_void>();
                (gl.vertex_attrib_pointer)(i as c_uint, count, gl::FLOAT, 0, stride, start);
            }
            (gl.draw_arrays)(gl::TRIANGLES, 0, (self.vertices.len() / FLOATS) as i32);
        }
        self.vertices.clear();
    }
}
