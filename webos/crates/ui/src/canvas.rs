//! Collects a frame's text and boxes, and draws them together.

use crate::atlas::{Atlas, Drawn, SIDE};
use crate::fonts::{Fonts, Shape, Style};
use crate::{Colour, LAYOUT};
use platform::gl::{self, Gl};
use std::ffi::{CStr, c_uint, c_void};

const VERTEX: &CStr = c"
attribute vec2 position; attribute vec2 texel; attribute vec4 colour;
varying vec2 v_texel; varying vec4 v_colour;
void main() { v_texel = texel; v_colour = colour; gl_Position = vec4(position, 0.0, 1.0); }";
// The texture's places need more than medium precision's ten bits.
const FRAGMENT: &CStr = c"
precision highp float;
varying vec2 v_texel; varying vec4 v_colour; uniform sampler2D atlas;
void main() { gl_FragColor = v_colour * texture2D(atlas, v_texel).a; }";
const FLOATS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// A letter, at a size in quarters of a pixel.
    Letter(Shape, u32),
    /// A filled circle of this radius, for corners.
    Circle(i32),
}

pub struct Canvas {
    fonts: Fonts,
    atlas: Atlas<Key>,
    vertices: Vec<f32>,
    size: (f32, f32),
    /// Applied to everything drawn from here on, for fading.
    pub opacity: f32,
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

fn circle(radius: i32) -> Drawn {
    let side = radius as usize * 2;
    let distance = |at: usize| at as f32 + 0.5 - radius as f32;
    let pixel = |i: usize| {
        let from_edge = radius as f32 - distance(i % side).hypot(distance(i / side));
        ((from_edge + 0.5).clamp(0.0, 1.0) * 255.0) as u8
    };
    Drawn { width: side, height: side, left: 0, top: 0, pixels: (0..side * side).map(pixel).collect() }
}

fn letter(fonts: &Fonts, shape: Shape, size: f32) -> Option<Drawn> {
    let outline = fonts.outline(shape, size)?;
    let area = outline.px_bounds();
    let (width, height) = (area.width() as usize, area.height() as usize);
    let mut pixels = vec![0; width * height];
    outline.draw(|x, y, covered| {
        if let Some(pixel) = pixels.get_mut(y as usize * width + x as usize) {
            *pixel = (covered.clamp(0.0, 1.0) * 255.0) as u8;
        }
    });
    Some(Drawn { width, height, left: area.min.x as i32, top: area.min.y as i32, pixels })
}

impl Canvas {
    /// Sets OpenGL up. The window it's for has to be open, and stay so.
    pub fn new(gl: &Gl, fonts: Fonts) -> Result<Canvas, String> {
        let (vertex, fragment) = (shader(gl, gl::VERTEX_SHADER, VERTEX)?, shader(gl, gl::FRAGMENT_SHADER, FRAGMENT)?);
        // SAFETY: names are C strings, and a texture without pixels takes a null pointer.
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
            // Letters are drawn at the size they're shown.
            (gl.tex_parameter_i)(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::NEAREST);
            (gl.tex_parameter_i)(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::NEAREST);
            (gl.pixel_store_i)(gl::UNPACK_ALIGNMENT, 1);
            let side = SIDE as i32;
            let (alpha, bytes) = (gl::ALPHA, gl::UNSIGNED_BYTE);
            (gl.tex_image_2d)(gl::TEXTURE_2D, 0, alpha as i32, side, side, 0, alpha, bytes, std::ptr::null());
            (gl.blend_func)(gl::ONE, gl::ONE_MINUS_SRC_ALPHA);
        }
        Ok(Canvas { fonts, atlas: Atlas::new(), vertices: Vec::new(), size: LAYOUT, opacity: 1.0 })
    }

    /// Starts a frame for a window of this size.
    pub fn start(&mut self, (width, height): (i32, i32)) {
        self.size = (width as f32, height as f32);
        self.vertices.clear();
        self.opacity = 1.0;
    }

    /// Screen pixels to each of the layout's, by height: what letters are drawn at.
    fn scale(&self) -> f32 {
        self.size.1 / LAYOUT.1
    }

    /// A box in screen pixels. The colours are for its top and bottom.
    fn quad(&mut self, [x, y, w, h]: [f32; 4], texels: [f32; 4], top: Colour, bottom: Colour) {
        let [u, v, uw, vh] = texels.map(|t| t / SIDE as f32);
        for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let (px, py) = ((x + w * cx) / self.size.0 * 2.0 - 1.0, 1.0 - (y + h * cy) / self.size.1 * 2.0);
            // Multiplied by the opacity, as the TV expects when it puts the window over the video.
            let [r, g, b, a] = if cy == 0.0 { top } else { bottom };
            let a = a * self.opacity;
            self.vertices.extend([px, py, u + uw * cx, v + vh * cy, r * a, g * a, b * a, a]);
        }
    }

    /// The layout's place on the screen, on whole pixels.
    fn place(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let (across, down) = (self.size.0 / LAYOUT.0, self.size.1 / LAYOUT.1);
        let (left, top) = ((x * across).round(), (y * down).round());
        [left, top, ((x + w) * across).round() - left, ((y + h) * down).round() - top]
    }

    /// A box that goes from one colour at the top to another at the bottom.
    pub fn shade(&mut self, area: [f32; 4], top: Colour, bottom: Colour) {
        // The middle of the solid corner.
        self.quad(self.place(area), [2.0, 2.0, 0.0, 0.0], top, bottom);
    }

    pub fn fill(&mut self, area: [f32; 4], colour: Colour) {
        self.shade(area, colour, colour);
    }

    /// A box with round corners.
    pub fn round(&mut self, area: [f32; 4], radius: f32, colour: Colour) {
        let [x, y, w, h] = self.place(area);
        let radius = (radius * self.scale()).round().min((w / 2.0).floor()).min((h / 2.0).floor());
        let Some(place) = self.atlas.get(Key::Circle(radius as i32), || (radius >= 1.0).then(|| circle(radius as i32)))
        else {
            return self.fill(area, colour);
        };
        let solid = [2.0, 2.0, 0.0, 0.0];
        self.quad([x + radius, y, w - 2.0 * radius, h], solid, colour, colour);
        self.quad([x, y + radius, radius, h - 2.0 * radius], solid, colour, colour);
        self.quad([x + w - radius, y + radius, radius, h - 2.0 * radius], solid, colour, colour);
        for (right, bottom) in [(false, false), (true, false), (false, true), (true, true)] {
            let to = [if right { x + w - radius } else { x }, if bottom { y + h - radius } else { y }, radius, radius];
            let from = |place: usize, far: bool| place as f32 + if far { radius } else { 0.0 };
            self.quad(to, [from(place.x, right), from(place.y, bottom), radius, radius], colour, colour);
        }
    }

    /// How wide a text is, in the layout's pixels.
    pub fn width(&mut self, style: Style, text: &str) -> f32 {
        self.fonts.lay_out(text, style.weight, style.size).1
    }

    /// Writes a text and gives its width. `y` is the line the letters stand on.
    pub fn text(&mut self, x: f32, y: f32, style: Style, colour: Colour, text: &str) -> f32 {
        let quarters = (style.size * self.scale() * 4.0).round() as u32;
        let size = quarters as f32 / 4.0;
        let (shapes, width) = self.fonts.lay_out(text, style.weight, size);
        let [left, line, ..] = self.place([x, y, 0.0, 0.0]);
        for (shape, at) in shapes {
            let fonts = &self.fonts;
            let Some(place) = self.atlas.get(Key::Letter(shape, quarters), || letter(fonts, shape, size)) else {
                continue;
            };
            let to = [
                (left + at).round() + place.left as f32,
                line + place.top as f32,
                place.width as f32,
                place.height as f32,
            ];
            let from = [place.x, place.y, place.width, place.height].map(|n| n as f32);
            self.quad(to, from, colour, colour);
        }
        width / self.scale()
    }

    /// Writes a text that ends at `x`.
    pub fn text_before(&mut self, x: f32, y: f32, style: Style, colour: Colour, text: &str) -> f32 {
        let width = self.width(style, text);
        self.text(x - width, y, style, colour, text)
    }

    /// As much of a text as fits, with … for the rest.
    pub fn shorten(&mut self, style: Style, text: &str, most: f32) -> String {
        if self.width(style, text) <= most {
            return text.to_owned();
        }
        let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        let short = |end: usize| format!("{}…", text[..end].trim_end());
        let fits = ends.partition_point(|end| self.width(style, &short(*end)) <= most);
        short(ends[fits.saturating_sub(1)])
    }

    /// Clears the window to transparent and draws the frame. True if it has to be drawn again, which
    /// is when there have been more different letters than there's room for.
    pub fn finish(&mut self, gl: &Gl) -> bool {
        let stride = (FLOATS * size_of::<f32>()) as i32;
        // SAFETY: each change has as many pixels as its place says. The pointers are into
        // `vertices`, which outlives the draw, and the count is its own.
        unsafe {
            for change in self.atlas.changes.drain(..) {
                let p = change.place;
                (gl.tex_sub_image_2d)(
                    gl::TEXTURE_2D,
                    0,
                    p.x as i32,
                    p.y as i32,
                    p.width as i32,
                    p.height as i32,
                    gl::ALPHA,
                    gl::UNSIGNED_BYTE,
                    change.pixels.as_ptr().cast(),
                );
            }
            (gl.viewport)(0, 0, self.size.0 as i32, self.size.1 as i32);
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
        let full = self.atlas.full;
        if full {
            self.atlas = Atlas::new();
        }
        full
    }
}
