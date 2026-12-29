//! The TV's fonts: LG's own, as its menus use, and others for scripts that one doesn't have.

use ab_glyph::{Font, FontRef, Glyph, GlyphId, OutlinedGlyph, PxScale, ScaleFont};
use memmap2::Mmap;
use std::collections::HashMap;
use std::fs::File;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Bold,
}

/// How text looks. The size is in the layout's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub size: f32,
    pub weight: Weight,
}

impl Style {
    pub const fn regular(size: f32) -> Style {
        Style { size, weight: Weight::Regular }
    }

    pub const fn bold(size: f32) -> Style {
        Style { size, weight: Weight::Bold }
    }
}

/// The first of each that's there is used: LG's on a TV, and common ones on a PC.
const MAIN: [&[&str]; 2] = [
    &[
        "/usr/share/fonts/LG_Smart_UI-Regular.ttf",
        "/usr/share/fonts/DroidSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "C:/Windows/Fonts/segoeui.ttf",
    ],
    &[
        "/usr/share/fonts/LG_Smart_UI-SemiBold.ttf",
        "/usr/share/fonts/LG_Smart_UI-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "C:/Windows/Fonts/segoeuib.ttf",
    ],
];

/// For characters the main font doesn't have, in the order they're tried.
const OTHERS: [&str; 16] = [
    "/usr/share/fonts/LG_Smart_UI_AR_HE_TH-Regular.ttf",
    "/usr/share/fonts/LG_Smart_UI_Urdu.ttf",
    "/usr/share/fonts/LG_Smart_UI_Devanagari.ttf",
    "/usr/share/fonts/LG_Smart_UI_Bengali.ttf",
    "/usr/share/fonts/LG_Smart_UI_Gurmukhi.ttf",
    "/usr/share/fonts/LG_Smart_UI_Gujarati.ttf",
    "/usr/share/fonts/LG_Smart_UI_Tamil.ttf",
    "/usr/share/fonts/LG_Smart_UI_Telugu.ttf",
    "/usr/share/fonts/LG_Smart_UI_Kannada.ttf",
    "/usr/share/fonts/LG_Smart_UI_Malayalam.ttf",
    "/usr/share/fonts/DroidSansArmenian.ttf",
    "/usr/share/fonts/DroidSansGeorgian.ttf",
    "/usr/share/fonts/LG_Smart_UI_SC.ttf",
    "/usr/share/fonts/LG_Smart_UI_JP.ttf",
    "/usr/share/fonts/DroidSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

/// Which font, by its place in `Fonts::loaded`, and which of its shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Shape {
    pub font: usize,
    pub glyph: u16,
}

pub struct Fonts {
    /// The two weights of the main font, then others as they're needed.
    loaded: Vec<FontRef<'static>>,
    /// Those of `OTHERS` that have been opened: where they are in `loaded`, if they could be read.
    others: Vec<Option<usize>>,
    /// The characters worked out so far. `None` for ones no font has.
    known: HashMap<(char, Weight), Option<Shape>>,
}

/// Opens a font for as long as the app runs. Only the parts that are used are read into memory.
fn open(path: &str) -> Option<FontRef<'static>> {
    let file = File::open(path).ok()?;
    // SAFETY: these are the system's fonts, on a part of the TV that can't be written to.
    let bytes: &'static Mmap = Box::leak(Box::new(unsafe { Mmap::map(&file) }.ok()?));
    FontRef::try_from_slice(bytes).ok()
}

impl Fonts {
    pub fn load() -> Result<Fonts, String> {
        let mut loaded = Vec::new();
        for paths in MAIN {
            loaded.push(paths.iter().find_map(|path| open(path)).ok_or("there's no font to write with")?);
        }
        Ok(Fonts { loaded, others: Vec::new(), known: HashMap::new() })
    }

    fn has(&self, font: usize, c: char) -> Option<Shape> {
        let glyph = self.loaded[font].glyph_id(c).0;
        (glyph != 0).then_some(Shape { font, glyph })
    }

    fn find(&mut self, c: char, weight: Weight) -> Option<Shape> {
        if let Some(shape) = self.has(weight as usize, c) {
            return Some(shape);
        }
        for (i, path) in OTHERS.iter().enumerate() {
            if i == self.others.len() {
                let font = open(path).map(|font| {
                    self.loaded.push(font);
                    self.loaded.len() - 1
                });
                self.others.push(font);
            }
            if let Some(shape) = self.others[i].and_then(|font| self.has(font, c)) {
                return Some(shape);
            }
        }
        None
    }

    fn shape(&mut self, c: char, weight: Weight) -> Option<Shape> {
        if let Some(shape) = self.known.get(&(c, weight)) {
            return *shape;
        }
        let shape = self.find(c, weight);
        self.known.insert((c, weight), shape);
        shape
    }

    /// The shapes a text is written with and where each starts, and how wide it is, all in screen
    /// pixels. `size` is the height of the font's em. Characters no font has are left out, or
    /// written plainly where that's possible: channel names are fond of ᴴᴰ and ⁴ᴷ.
    pub(crate) fn lay_out(&mut self, text: &str, weight: Weight, size: f32) -> (Vec<(Shape, f32)>, f32) {
        let mut out: Vec<(Shape, f32)> = Vec::new();
        let mut x = 0.0;
        for c in text.chars().filter(|c| !c.is_control()) {
            let shapes: Vec<Shape> = match self.shape(c, weight) {
                Some(shape) => vec![shape],
                None => c.nfkc().filter(|plain| *plain != c).filter_map(|plain| self.shape(plain, weight)).collect(),
            };
            for shape in shapes {
                let font = self.loaded[shape.font].as_scaled(scale(&self.loaded[shape.font], size));
                if let Some((last, _)) = out.last().filter(|(last, _)| last.font == shape.font) {
                    x += font.kern(GlyphId(last.glyph), GlyphId(shape.glyph));
                }
                out.push((shape, x));
                x += font.h_advance(GlyphId(shape.glyph));
            }
        }
        (out, x)
    }

    /// A shape's outline, ready to be filled in. `None` for a space.
    pub(crate) fn outline(&self, shape: Shape, size: f32) -> Option<OutlinedGlyph> {
        let font = &self.loaded[shape.font];
        let glyph: Glyph = GlyphId(shape.glyph).with_scale(scale(font, size));
        font.outline_glyph(glyph)
    }
}

/// Fonts are usually measured by their em, and this library measures from the top of the tallest
/// letter to the bottom of the lowest.
fn scale(font: &FontRef, size: f32) -> PxScale {
    let em = font.units_per_em().unwrap_or(1000.0);
    PxScale::from(size * font.height_unscaled() / em)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_as_wide_as_its_letters() {
        let mut fonts = Fonts::load().unwrap();
        let (shapes, width) = fonts.lay_out("BBC Two", Weight::Regular, 40.0);
        assert_eq!(shapes.len(), 7);
        assert!((100.0..200.0).contains(&width), "{width}");
        let (_, twice) = fonts.lay_out("BBC Two", Weight::Regular, 80.0);
        assert!((twice - 2.0 * width).abs() < 0.5);
        assert!(fonts.lay_out("BBC Two", Weight::Bold, 40.0).1 > width);
        assert_eq!(fonts.lay_out("a\n\u{7}b", Weight::Regular, 40.0).0.len(), 2);
    }

    #[test]
    fn characters_no_font_has_are_written_plainly_or_left_out() {
        let mut fonts = Fonts::load().unwrap();
        // A letter in a circle nothing has, and one that's private, so it means nothing.
        let (shapes, _) = fonts.lay_out("\u{1F1E6}\u{E123}x", Weight::Regular, 40.0);
        assert!(shapes.len() <= 2);
        for c in "ＡＢ".chars() {
            fonts.known.insert((c, Weight::Regular), None);
        }
        let plain = fonts.lay_out("AB", Weight::Regular, 40.0).0;
        assert_eq!(fonts.lay_out("ＡＢ", Weight::Regular, 40.0).0, plain);
    }
}
