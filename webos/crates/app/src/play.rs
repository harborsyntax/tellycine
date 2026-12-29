//! Changing channels with LG's own player, and how long each part takes.

use crate::channels::{Channel, hide};
use crate::log;
use platform::tv_player::{Said, TvPlayer};
use platform::window::{VideoWindow, Window};
use serde_json::Value;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Idle,
    /// Asked for an address, and waiting for the service's name for it.
    Loading,
    Open,
    Closing,
}

/// One of the two ways to play a channel.
pub trait Playback {
    /// Changes to a channel.
    fn start(&mut self, index: usize, channels: &[Channel]);
    /// Leaves nothing playing.
    fn stop(&mut self);
    /// Takes what's happened since last time. True if there's something new to draw.
    fn update(&mut self, window: &Window, channels: &[Channel]) -> bool;
    /// Which settings to try from the next channel on, where there's a choice.
    fn trial(&mut self, _number: usize) {}
    fn playing(&self) -> bool;
    fn status(&self) -> &str;
    fn finish(self: Box<Self>, window: &Window);
}

pub fn place(window: &Window, video: &VideoWindow, picture: (i32, i32)) {
    let to = fit(picture, window.size());
    match window.place_video(video, picture, to) {
        Ok(()) => log!("video: {}x{} shown at {to:?}", picture.0, picture.1),
        Err(e) => log!("{e}"),
    }
}

pub struct TvPlay {
    player: TvPlayer,
    video: VideoWindow,
    state: State,
    /// The channel to play once the current one has closed.
    wanted: Option<usize>,
    /// The app has gone to the background, so a stream that's still opening is to be closed.
    stopped: bool,
    /// The channel playing, or being opened.
    current: usize,
    asked: Instant,
    playing: bool,
    status: String,
    picture: Option<String>,
    seen: Vec<String>,
}

/// Where a picture goes in the window. SD is stretched to 16:9, as its size doesn't say its shape.
fn fit(picture: (i32, i32), window: (i32, i32)) -> [i32; 4] {
    let (w, h) = window;
    if picture.0 <= 0 || picture.1 <= 576 {
        return [0, 0, w, h];
    }
    let shape = picture.0 as f64 / picture.1 as f64;
    let (across, down) = ((h as f64 * shape).round() as i32, (w as f64 / shape).round() as i32);
    if (across - w).abs() <= 4 || (down - h).abs() <= 4 {
        [0, 0, w, h]
    } else if across < w {
        [(w - across) / 2, 0, across, h]
    } else {
        [0, (h - down) / 2, w, down]
    }
}

impl TvPlay {
    pub fn new(window: &Window, app: &str) -> Result<TvPlay, String> {
        let player = TvPlayer::new(app)?;
        let video = window.open_video()?;
        log!("video window: {}", video.id());
        let play = TvPlay {
            player,
            video,
            state: State::Idle,
            wanted: None,
            stopped: false,
            current: 0,
            asked: Instant::now(),
            playing: false,
            status: String::new(),
            picture: None,
            seen: Vec::new(),
        };
        place(window, &play.video, (1920, 1080));
        Ok(play)
    }

    fn close(&mut self) {
        self.state = if self.player.unload() { State::Closing } else { State::Idle };
    }

    fn load(&mut self, channels: &[Channel]) {
        if self.state != State::Idle {
            return;
        }
        let Some(index) = self.wanted.take() else { return };
        self.current = index;
        self.seen.clear();
        self.picture = None;
        match self.player.load(&channels[index].address, &self.video.id()) {
            Ok(()) => self.state = State::Loading,
            Err(e) => self.failed(&hide(&e, &channels[index])),
        }
    }

    fn failed(&mut self, why: &str) {
        log!("  FAILED {why}");
        self.status = format!("Failed: {why}");
    }

    fn take(&mut self, said: Said, window: &Window, channels: &[Channel]) {
        let after = said.at.saturating_duration_since(self.asked).as_millis();
        let text =
            |what: &Value| hide(&what.to_string(), &channels[self.current]).chars().take(700).collect::<String>();
        match said.to {
            "load" => {
                log!("  {after} ms load answered: {}", text(&said.what));
                let media = said.what["mediaId"].as_str().map(str::to_owned);
                self.state = State::Idle;
                match media {
                    Some(media) => {
                        self.state = State::Open;
                        if let Err(e) = self.player.opened(&media) {
                            self.failed(&hide(&e, &channels[self.current]));
                        }
                        if self.wanted.is_some() || self.stopped {
                            self.close();
                        }
                    }
                    None => {
                        let why = text(&said.what);
                        self.failed(&why);
                    }
                }
                self.load(channels);
            }
            "unload" => {
                log!("  {after} ms old stream closed: {}", text(&said.what));
                self.state = State::Idle;
                self.load(channels);
            }
            "event" => {
                let Value::Object(events) = &said.what else { return };
                for (name, value) in events {
                    self.event(name, value, after, window, channels);
                }
            }
            to => log!("  {after} ms {to} answered: {}", text(&said.what)),
        }
    }

    fn event(&mut self, name: &str, value: &Value, after: u128, window: &Window, channels: &[Channel]) {
        // An old stream's last words can arrive after it's closed.
        if value["mediaId"].as_str().is_some_and(|id| Some(id) != self.player.media()) {
            return;
        }
        // These come several times a second: once each is enough for the log.
        let often = ["currentTime", "bufferRange", "streamingInfo", "customizedStreamingInfo"].contains(&name);
        if !(often && self.seen.iter().any(|s| s == name)) {
            let said: String = hide(&value.to_string(), &channels[self.current]).chars().take(700).collect();
            log!("  {after} ms {name}: {said}");
            self.seen.push(name.to_owned());
        }
        match name {
            "videoInfo" => {
                let side = |name: &str| value[name].as_i64().unwrap_or(0) as i32;
                let picture = (side("width"), side("height"));
                if picture.0 > 0 && picture.1 > 0 {
                    place(window, &self.video, picture);
                    self.picture = Some(format!(
                        "{}x{} {} {} fps {}",
                        picture.0,
                        picture.1,
                        value["scanType"].as_str().unwrap_or("?"),
                        value["frameRate"],
                        value["codec"].as_str().unwrap_or("?")
                    ));
                }
            }
            "playing" if !self.playing => {
                self.playing = true;
                let picture = self.picture.as_deref().unwrap_or("no picture details");
                self.status = format!("Playing after {after} ms, {picture}");
            }
            "error" => {
                let why = hide(&value.to_string(), &channels[self.current]);
                self.failed(&why);
            }
            _ => {}
        }
    }
}

impl Playback for TvPlay {
    /// Changes to a channel. While another is opening or closing, that finishes first.
    fn start(&mut self, index: usize, channels: &[Channel]) {
        self.asked = Instant::now();
        self.playing = false;
        self.status = "Opening...".into();
        self.wanted = Some(index);
        self.stopped = false;
        log!("channel {}: {}", index + 1, channels[index].name);
        if self.state == State::Open {
            self.close();
        }
        self.load(channels);
    }

    fn stop(&mut self) {
        self.wanted = None;
        self.stopped = true;
        self.playing = false;
        if self.state == State::Open {
            self.close();
        }
    }

    fn update(&mut self, window: &Window, channels: &[Channel]) -> bool {
        let mut changed = false;
        while let Some(said) = self.player.next() {
            changed = true;
            self.take(said, window, channels);
        }
        changed
    }

    fn playing(&self) -> bool {
        self.playing
    }

    fn status(&self) -> &str {
        &self.status
    }

    fn finish(mut self: Box<Self>, window: &Window) {
        self.stop();
        window.close_video(self.video);
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn a_widescreen_picture_fills_a_shrunken_window() {
        assert_eq!(fit((1920, 1080), (1884, 1060)), [0, 0, 1884, 1060]);
        assert_eq!(fit((3840, 2160), (1884, 1060)), [0, 0, 1884, 1060]);
        assert_eq!(fit((720, 576), (1884, 1060)), [0, 0, 1884, 1060]);
    }

    #[test]
    fn other_shapes_get_bars_inside_the_window() {
        assert_eq!(fit((1440, 1080), (1920, 1080)), [240, 0, 1440, 1080]);
        assert_eq!(fit((1920, 800), (1920, 1080)), [0, 140, 1920, 800]);
    }
}
