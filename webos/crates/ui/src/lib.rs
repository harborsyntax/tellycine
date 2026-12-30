//! Draws the interface: text in the TV's own font, and plain and rounded boxes. Everything is laid
//! out for a 1920×1080 screen and fitted to the window's real size, which the TV can change.

mod atlas;
mod canvas;
pub mod fonts;
mod pictures;

pub use canvas::Canvas;
pub use fonts::{Fonts, Style, Weight};
pub use pictures::Picture;

/// Red, green, blue and opacity, from 0 to 1.
pub type Colour = [f32; 4];

/// The size everything is laid out for.
pub const LAYOUT: (f32, f32) = (1920.0, 1080.0);
