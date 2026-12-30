//! Reads live streams: connects, splits MPEG-TS into its video and sound, and says what they are.
//! Knows nothing of the TV, so it's all tested on a PC.

pub mod audio;
mod bits;
pub mod http;
pub mod latm;
pub mod ts;
pub mod video;
