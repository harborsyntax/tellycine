//! Reads the playlists and guides IPTV providers give: M3U files, the Xtream Codes API and XMLTV.
//! Written to match the Android app's `core`, tests included, so both read them the same way. Only
//! what Live TV needs is kept.

pub mod address;
pub mod m3u;
pub mod matcher;
pub mod private;
pub mod xmltv;
pub mod xtream;
