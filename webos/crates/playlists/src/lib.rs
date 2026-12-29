//! Reads the playlists IPTV providers give: M3U files and the Xtream Codes API. Written to match the
//! Android app's `core`, tests included, so both read a playlist the same way. Only what Live TV
//! needs is kept.

pub mod address;
pub mod m3u;
pub mod private;
pub mod xtream;
