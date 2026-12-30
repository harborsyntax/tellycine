//! Collects a frame's text and boxes, and draws them together.

use crate::atlas::{Atlas, Drawn, SIDE};
use crate::fonts::{Fonts, Shape, Style, Weight};
use crate::pictures::{self, Picture, Pictures};
use crate::{Colour, LAYOUT};
use platform::gl::{self, Gl};
use std::collections::HashMap;
use std::ffi::{CStr, c_uint, c_void};
use std::rc::Rc;

const VERTEX: &CStr = c"
attribute vec2 position; attribute vec2 texel; attribute vec4 colour;
varying vec2 v_texel; varying vec4 v_colour;
void main() { v_texel = texel; v_colour = colour; gl_Position = vec4(position, 0.0, 1.0); }";
// The texture's places need more than medium precision's ten bits.
const FRAGMENT: &CStr = c"
precision highp float;
varying vec2 v_texel; varying vec4 v_colour; uniform sampler2D atlas;
void main() { gl_FragColor = v_colour * texture2D(atlas, v_texel).a; }";
/// For pictures, which have colours of their own.
const PICTURE: &CStr = c"
precision highp float;
varying vec2 v_texel; varying vec4 v_colour; uniform sampler2D atlas;
void main() { gl_FragColor = v_colour.a * texture2D(atlas, v_texel); }";
const FLOATS: usize = 8;
/// How many texts are remembered before starting again.
const TEXTS: usize = 4000;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// A letter, at a size in quarters of a pixel.
    Letter(Shape, u32),
    /// A filled circle of this radius, for corners.
    Circle(i32),
    /// A heart this wide.
    Heart(i32),
    /// A loudspeaker this wide, and whether its sound's on.
    Speaker(i32, bool),
}

/// A text's shapes, where each starts, and how wide it all is, in screen pixels.
struct Line {
    shapes: Vec<(Shape, f32)>,
    width: f32,
}

/// Texts already worked out, by their size in quarters of a pixel: most are the same as in the last
/// frame.
#[derive(Default)]
struct Texts {
    lines: HashMap<(u32, Weight), HashMap<String, Rc<Line>>>,
    /// Shortened to fit so many pixels.
    short: HashMap<(u32, Weight, u32), HashMap<String, String>>,
    count: usize,
}

/// Which of the two textures something's drawn from: shapes, or pictures.
#[derive(Clone, Copy, PartialEq, Eq)]
enum From {
    Shapes,
    Pictures,
}

pub struct Canvas {
    fonts: Fonts,
    texts: Texts,
    atlas: Atlas<Key>,
    pictures: Pictures,
    vertices: Vec<f32>,
    /// Where in `vertices` those from each texture end, in the order they're drawn.
    runs: Vec<(From, usize)>,
    /// The program and texture for shapes, and for pictures.
    shapes: (c_uint, c_uint),
    colours: (c_uint, c_uint),
    size: (f32, f32),
    /// Applied to everything drawn from here on, for fading.
    pub opacity: f32,
    /// The part of the layout that's drawn on, for things that scroll. In screen pixels.
    clip: Option<[f32; 4]>,
}

/// The part of an area that's inside another, and the part of the texture that goes there.
fn cut(area: [f32; 4], texels: [f32; 4], clip: [f32; 4]) -> Option<([f32; 4], [f32; 4])> {
    let ([x, y, w, h], [cx, cy, cw, ch]) = (area, clip);
    let (left, top) = (x.max(cx), y.max(cy));
    let (width, height) = ((x + w).min(cx + cw) - left, (y + h).min(cy + ch) - top);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let [u, v, uw, vh] = texels;
    let part = [u + uw * (left - x) / w, v + vh * (top - y) / h, uw * width / w, vh * height / h];
    Some(([left, top, width, height], part))
}

/// What's left of an area this size without the holes in it, in boxes.
fn around((width, height): (f32, f32), holes: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let mut edges = vec![0.0, height];
    edges.extend(holes.iter().flat_map(|[_, y, _, h]| [*y, y + h]));
    edges.sort_by(f32::total_cmp);
    let mut out = Vec::new();
    for band in edges.windows(2).filter(|band| band[1] > band[0]) {
        let (top, tall) = (band[0], band[1] - band[0]);
        let mut across: Vec<_> = holes.iter().filter(|[_, y, _, h]| *y <= top && y + h >= band[1]).collect();
        across.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut left = 0.0;
        for [x, _, w, _] in across {
            out.push([left, top, x - left, tall]);
            left = x + w;
        }
        out.push([left, top, width - left, tall]);
    }
    out.retain(|[_, _, w, h]| *w > 0.0 && *h > 0.0);
    out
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

/// A heart from its usual equation.
fn heart(side: i32) -> Drawn {
    let inside = |x: f32, y: f32| {
        let (x, y) = (x * 2.4 - 1.2, 1.22 - y * 2.4);
        let round = x * x + y * y - 1.0;
        round * round * round - x * x * y * y * y <= 0.0
    };
    shape(side, inside)
}

/// What's inside a shape, in a square from 0 to 1 each way, with the edges smoothed.
fn shape(side: i32, inside: impl Fn(f32, f32) -> bool) -> Drawn {
    let side = side as usize;
    let pixel = |i: usize| {
        let covered = (0..16).filter(|part| {
            let within = |place: usize, part: usize| (place as f32 + (part as f32 + 0.5) / 4.0) / side as f32;
            inside(within(i % side, part % 4), within(i / side, part / 4))
        });
        (covered.count() * 255 / 16) as u8
    };
    Drawn { width: side, height: side, left: 0, top: 0, pixels: (0..side * side).map(pixel).collect() }
}

/// A loudspeaker, with sound coming from it or crossed out.
fn speaker(side: i32, on: bool) -> Drawn {
    let inside = |x: f32, y: f32| {
        let up = (y - 0.5).abs();
        let cone = (0.04..0.26).contains(&x) && up < 0.15 || (0.22..0.5).contains(&x) && up < 0.12 + (x - 0.22) * 1.0;
        let from = (x - 0.46).hypot(y - 0.5);
        let ahead = x > 0.46 && up < (x - 0.46) * 1.2;
        let waves = ahead && [0.24, 0.42].iter().any(|at: &f32| (from - at).abs() < 0.045);
        let (cx, cy) = ((x - 0.78).abs(), up);
        let cross = cx < 0.16 && cy < 0.16 && (cx - cy).abs() < 0.055;
        cone || if on { waves } else { cross }
    };
    shape(side, inside)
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

fn program(gl: &Gl, fragment: &CStr) -> Result<c_uint, String> {
    let (vertex, fragment) = (shader(gl, gl::VERTEX_SHADER, VERTEX)?, shader(gl, gl::FRAGMENT_SHADER, fragment)?);
    // SAFETY: the names are C strings.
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
        if ok == 0 { Err("the shaders didn't link".into()) } else { Ok(program) }
    }
}

/// An empty square texture. What's in it is drawn at its own size.
fn texture(gl: &Gl, side: usize, format: c_uint) -> c_uint {
    let side = side as i32;
    // SAFETY: a texture without pixels takes a null pointer.
    unsafe {
        let mut texture = 0;
        (gl.gen_textures)(1, &mut texture);
        (gl.bind_texture)(gl::TEXTURE_2D, texture);
        (gl.tex_parameter_i)(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::NEAREST);
        (gl.tex_parameter_i)(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::NEAREST);
        let bytes = gl::UNSIGNED_BYTE;
        (gl.tex_image_2d)(gl::TEXTURE_2D, 0, format as i32, side, side, 0, format, bytes, std::ptr::null());
        texture
    }
}

impl Canvas {
    /// Sets OpenGL up. The window it's for has to be open, and stay so.
    pub fn new(gl: &Gl, fonts: Fonts) -> Result<Canvas, String> {
        let shapes = (program(gl, FRAGMENT)?, texture(gl, SIDE, gl::ALPHA));
        let colours = (program(gl, PICTURE)?, texture(gl, pictures::SIDE, gl::RGBA));
        // SAFETY: these take no pointers.
        unsafe {
            (gl.pixel_store_i)(gl::UNPACK_ALIGNMENT, 1);
            (gl.blend_func)(gl::ONE, gl::ONE_MINUS_SRC_ALPHA);
        }
        Ok(Canvas {
            fonts,
            texts: Texts::default(),
            atlas: Atlas::new(),
            pictures: Pictures::new(),
            vertices: Vec::new(),
            runs: Vec::new(),
            shapes,
            colours,
            size: LAYOUT,
            opacity: 1.0,
            clip: None,
        })
    }

    /// Starts a frame for a window of this size.
    pub fn start(&mut self, (width, height): (i32, i32)) {
        self.size = (width as f32, height as f32);
        self.vertices.clear();
        self.runs.clear();
        self.pictures.start();
        self.opacity = 1.0;
        self.clip = None;
    }

    /// Keeps to this area from here on, or to nothing in particular.
    pub fn clip(&mut self, area: Option<[f32; 4]>) {
        self.clip = area.map(|area| self.place(area));
    }

    /// Screen pixels to each of the layout's, by height: what letters are drawn at.
    fn scale(&self) -> f32 {
        self.size.1 / LAYOUT.1
    }

    /// A box in screen pixels. The colours are for its top and bottom.
    fn quad(&mut self, area: [f32; 4], texels: [f32; 4], top: Colour, bottom: Colour) {
        self.quad_from(From::Shapes, area, texels, top, bottom);
    }

    fn quad_from(&mut self, from: From, area: [f32; 4], texels: [f32; 4], top: Colour, bottom: Colour) {
        let ([x, y, w, h], texels) = match self.clip {
            None => (area, texels),
            Some(clip) => match cut(area, texels, clip) {
                Some(rest) => rest,
                None => return,
            },
        };
        let side = if from == From::Shapes { SIDE } else { pictures::SIDE };
        let [u, v, uw, vh] = texels.map(|t| t / side as f32);
        for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let (px, py) = ((x + w * cx) / self.size.0 * 2.0 - 1.0, 1.0 - (y + h * cy) / self.size.1 * 2.0);
            // Multiplied by the opacity, as the TV expects when it puts the window over the video.
            let [r, g, b, a] = if cy == 0.0 { top } else { bottom };
            let a = a * self.opacity;
            self.vertices.extend([px, py, u + uw * cx, v + vh * cy, r * a, g * a, b * a, a]);
        }
        let end = self.vertices.len();
        match self.runs.last_mut() {
            Some((last, until)) if *last == from => *until = end,
            _ => self.runs.push((from, end)),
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

    /// Fills the whole screen but for these, which don't overlap.
    pub fn fill_around(&mut self, holes: &[[f32; 4]], colour: Colour) {
        around(LAYOUT, holes).into_iter().for_each(|area| self.fill(area, colour));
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

    /// A picture at its own size in the middle of an area.
    pub fn picture(&mut self, area: [f32; 4], picture: &Picture) {
        let Some(from) = self.pictures.place(picture) else { return };
        let [x, y, w, h] = self.place(area);
        let (width, height) = (picture.width as f32, picture.height as f32);
        let to = [x + ((w - width) / 2.0).round(), y + ((h - height) / 2.0).round(), width, height];
        let white = [1.0; 4];
        self.quad_from(From::Pictures, to, [from[0] as f32, from[1] as f32, width, height], white, white);
    }

    /// A heart that fills a square of this size.
    pub fn heart(&mut self, x: f32, y: f32, size: f32, colour: Colour) {
        self.square(x, y, size, colour, Key::Heart, heart);
    }

    /// A loudspeaker in a square of this size, with its sound on or off.
    pub fn speaker(&mut self, x: f32, y: f32, size: f32, on: bool, colour: Colour) {
        self.square(x, y, size, colour, |side| Key::Speaker(side, on), |side| speaker(side, on));
    }

    fn square(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        colour: Colour,
        key: impl Fn(i32) -> Key,
        draw: impl Fn(i32) -> Drawn,
    ) {
        let [x, y, ..] = self.place([x, y, 0.0, 0.0]);
        let side = (size * self.scale()).round().max(1.0);
        if let Some(place) = self.atlas.get(key(side as i32), || Some(draw(side as i32))) {
            self.quad([x, y, side, side], [place.x as f32, place.y as f32, side, side], colour, colour);
        }
    }

    /// The size letters are drawn at, in quarters of a pixel.
    fn quarters(&self, style: Style) -> u32 {
        (style.size * self.scale() * 4.0).round() as u32
    }

    fn line(&mut self, style: Style, text: &str) -> Rc<Line> {
        let quarters = self.quarters(style);
        if let Some(line) = self.texts.lines.get(&(quarters, style.weight)).and_then(|lines| lines.get(text)) {
            return line.clone();
        }
        if self.texts.count > TEXTS {
            self.texts = Texts::default();
        }
        let (shapes, width) = self.fonts.lay_out(text, style.weight, quarters as f32 / 4.0);
        let line = Rc::new(Line { shapes, width });
        self.texts.count += 1;
        self.texts.lines.entry((quarters, style.weight)).or_default().insert(text.to_owned(), line.clone());
        line
    }

    /// How wide a text is, in the layout's pixels.
    pub fn width(&mut self, style: Style, text: &str) -> f32 {
        self.line(style, text).width / self.scale()
    }

    /// Writes a text and gives its width. `y` is the line the letters stand on.
    pub fn text(&mut self, x: f32, y: f32, style: Style, colour: Colour, text: &str) -> f32 {
        let (line, quarters) = (self.line(style, text), self.quarters(style));
        let [left, foot, ..] = self.place([x, y, 0.0, 0.0]);
        for (shape, at) in &line.shapes {
            let fonts = &self.fonts;
            let draw = || letter(fonts, *shape, quarters as f32 / 4.0);
            let Some(place) = self.atlas.get(Key::Letter(*shape, quarters), draw) else { continue };
            let to = [
                (left + at).round() + place.left as f32,
                foot + place.top as f32,
                place.width as f32,
                place.height as f32,
            ];
            let from = [place.x, place.y, place.width, place.height].map(|n| n as f32);
            self.quad(to, from, colour, colour);
        }
        line.width / self.scale()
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
        let key = (self.quarters(style), style.weight, most.max(0.0) as u32);
        if let Some(short) = self.texts.short.get(&key).and_then(|short| short.get(text)) {
            return short.clone();
        }
        let (whole, scale) = (self.line(style, text), self.scale());
        // Where to cut it, near enough, from where each letter is; then exactly.
        let room = (most - self.width(style, "…")) * scale;
        let fits = whole.shapes.partition_point(|(_, at)| *at <= room).min(text.chars().count());
        let cut = |letters: usize| text.char_indices().nth(letters).map_or(text, |(end, _)| &text[..end]).trim_end();
        let mut letters = fits;
        let mut lay_out = |text: &str| {
            let quarters = key.0 as f32 / 4.0;
            self.fonts.lay_out(text, style.weight, quarters).1
        };
        while letters > 0 && lay_out(&format!("{}…", cut(letters))) > most * scale {
            letters -= 1;
        }
        let short = format!("{}…", cut(letters));
        self.texts.count += 1;
        self.texts.short.entry(key).or_default().insert(text.to_owned(), short.clone());
        short
    }

    /// Splits a text into lines that fit, the last of them shortened if there's more.
    pub fn wrap(&mut self, style: Style, text: &str, most: f32, lines: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut rest = text.split_whitespace().peekable();
        while rest.peek().is_some() && out.len() < lines {
            if out.len() + 1 == lines {
                let last = rest.collect::<Vec<_>>().join(" ");
                out.push(self.shorten(style, &last, most));
                break;
            }
            let (mut line, mut width) = (String::new(), 0.0);
            let space = self.width(style, " ");
            while let Some(word) = rest.peek() {
                let word_width = self.width(style, word);
                if !line.is_empty() && width + space + word_width > most {
                    break;
                }
                if !line.is_empty() {
                    line.push(' ');
                    width += space;
                }
                line += word;
                width += word_width;
                rest.next();
            }
            out.push(self.shorten(style, &line, most));
        }
        out
    }

    /// Clears the window to transparent and draws the frame. True if it has to be drawn again, which
    /// is when there have been more different letters than there's room for.
    pub fn finish(&mut self, gl: &Gl) -> bool {
        let stride = (FLOATS * size_of::<f32>()) as i32;
        // SAFETY: each change has as many pixels as its place says. The pointers are into
        // `vertices`, which outlives the draws, and `runs` are parts of it.
        unsafe {
            (gl.bind_texture)(gl::TEXTURE_2D, self.colours.1);
            for ([x, y], picture) in self.pictures.changes.drain(..) {
                (gl.tex_sub_image_2d)(
                    gl::TEXTURE_2D,
                    0,
                    x as i32,
                    y as i32,
                    picture.width as i32,
                    picture.height as i32,
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    picture.pixels.as_ptr().cast(),
                );
            }
            (gl.bind_texture)(gl::TEXTURE_2D, self.shapes.1);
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
            let mut start = 0;
            for (from, end) in self.runs.drain(..) {
                let (program, texture) = if from == From::Shapes { self.shapes } else { self.colours };
                (gl.use_program)(program);
                (gl.bind_texture)(gl::TEXTURE_2D, texture);
                (gl.draw_arrays)(gl::TRIANGLES, (start / FLOATS) as i32, ((end - start) / FLOATS) as i32);
                start = end;
            }
        }
        self.vertices.clear();
        let full = self.atlas.full;
        if full {
            self.atlas = Atlas::new();
        }
        full
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_outside_the_clip_is_cut_off() {
        let (letter, clip) = ([10.0, 10.0, 20.0, 10.0], [20.0, 0.0, 100.0, 100.0]);
        assert_eq!(
            cut(letter, [100.0, 50.0, 20.0, 10.0], clip),
            Some(([20.0, 10.0, 10.0, 10.0], [110.0, 50.0, 10.0, 10.0]))
        );
        assert_eq!(cut([30.0, 10.0, 5.0, 5.0], [0.0; 4], clip), Some(([30.0, 10.0, 5.0, 5.0], [0.0; 4])));
        assert_eq!(cut([0.0, 0.0, 20.0, 5.0], [0.0; 4], clip), None);
    }

    #[test]
    fn a_heart_has_a_notch_and_a_point() {
        let heart = heart(24);
        let at = |x: usize, y: usize| heart.pixels[y * 24 + x];
        assert_eq!((at(12, 0), at(7, 3), at(17, 3), at(12, 12)), (0, 255, 255, 255));
        assert!(at(12, 21) > 0 && at(2, 21) == 0 && at(21, 21) == 0);
    }

    #[test]
    fn a_loudspeaker_shows_whether_it_can_be_heard() {
        let at = |on, x: usize, y: usize| speaker(40, on).pixels[y * 40 + x];
        assert!([true, false].iter().all(|on| at(*on, 14, 20) == 255 && at(*on, 2, 2) == 0));
        // Its nearest wave, and the middle of the cross.
        assert_eq!((at(true, 28, 20), at(false, 31, 20)), (255, 255));
        assert_eq!((at(true, 31, 20), at(false, 31, 14)), (0, 0));
    }

    #[test]
    fn everything_around_the_holes_is_filled_once() {
        let holes = [[10.0, 20.0, 30.0, 40.0], [50.0, 30.0, 40.0, 10.0]];
        for holes in [&holes[..], &holes[..1], &[]] {
            let areas = around((100.0, 100.0), holes);
            for (x, y) in (0..100).flat_map(|x| (0..100).map(move |y| (x as f32 + 0.5, y as f32 + 0.5))) {
                let within = |[l, t, w, h]: &&[f32; 4]| (*l..l + w).contains(&x) && (*t..t + h).contains(&y);
                let expected = usize::from(!holes.iter().any(|hole| within(&hole)));
                assert_eq!(areas.iter().filter(within).count(), expected, "{x} {y}");
            }
        }
    }
}
