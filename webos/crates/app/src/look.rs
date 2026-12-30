//! Colours and margins, after the Android TV app's Warm theme.

use ui::Colour;

pub const SOLID: Colour = [0.067, 0.051, 0.035, 1.0];
/// Over the picture.
pub const BACK: Colour = [0.067, 0.051, 0.035, 0.94];
pub const CLEAR: Colour = [0.067, 0.051, 0.035, 0.0];
/// Darkens what's behind something else.
pub const SHADE: Colour = [0.0, 0.0, 0.0, 0.55];
pub const CHIP: Colour = [1.0, 1.0, 1.0, 0.14];
pub const ACCENT: Colour = [1.0, 0.725, 0.32, 1.0];
pub const TEXT: Colour = [0.95, 0.92, 0.88, 1.0];
pub const FAINT: Colour = [0.78, 0.74, 0.69, 1.0];
pub const BLUE: Colour = [0.25, 0.5, 1.0, 1.0];
/// What's highlighted, and text on it.
pub const LIT: Colour = [1.0, 0.86, 0.69, 1.0];
pub const ON_LIT: Colour = [0.16, 0.1, 0.03, 1.0];
pub const FAINT_ON_LIT: Colour = [0.38, 0.28, 0.16, 1.0];
/// Behind logos, and behind dark ones.
pub const TILE: Colour = [0.178, 0.16, 0.146, 1.0];
pub const LIGHT_TILE: Colour = [0.86, 0.84, 0.81, 1.0];
/// Programmes in the guide: on now, over or later, and where nothing's known.
pub const ON_NOW: Colour = [0.33, 0.26, 0.165, 1.0];
pub const LATER: Colour = [0.178, 0.16, 0.146, 1.0];
pub const UNKNOWN: Colour = [0.11, 0.094, 0.08, 1.0];

pub const LEFT: f32 = 96.0;
pub const RIGHT: f32 = 1920.0 - LEFT;
