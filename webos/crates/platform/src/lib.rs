//! The window, the remote and what the TV offers. The LG parts only exist in builds for the TV; on
//! a PC the same calls do nothing, so the app can run in a window there.

pub mod avcodec;
pub mod device;
pub mod gl;
pub mod keys;
pub mod luna;
pub mod pulse;
mod sdl;
pub mod starfish;
pub mod startup;
pub mod tv_player;
pub mod window;
