//! Keeps a channel playing: opens it, opens it again if it fails, and knows how it's going.

use crate::decoder::{Output, Share};
use crate::log;
use crate::{decoder, languages, lg};
use platform::window::{VideoWindow, Window};
use player::{Closing, Format, HLS, News, Session, Stats, Wanted, sound};
use playlists::address::is_hls;
use playlists::private::hide;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use stream::http::Source;
use stream::ts::{Codec, Track};

/// The waits before opening a channel that failed again. The last is repeated.
const WAITS: [u64; 6] = [500, 1000, 2000, 4000, 8000, 15_000];
/// Playing for this long means a channel works, so the waits start from the shortest again.
const WORKS: Duration = Duration::from_secs(10);
/// How many times to open one of two channels again before leaving it to whoever's watching. Some
/// providers hang up on one of them when they're opened too often.
const TRIES: usize = 3;
/// How long one of two channels can be decoding before it's clear there won't be a picture.
const STUCK: Duration = Duration::from_secs(10);
/// A channel that's opening for longer than this says so.
const SLOW: Duration = Duration::from_millis(1200);

#[derive(Clone, Debug, PartialEq)]
enum State {
    /// Nothing's open.
    Off,
    Opening,
    Playing,
    /// The picture has stopped, and may carry on.
    Stalled,
    /// It isn't working, and why. Kept until there's a picture, through trying again.
    Failed(String),
}

/// What matters to whoever's watching.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// There's a picture.
    Picture,
    /// There isn't one any more.
    Trouble,
}

/// Part of the window, as fractions of its width and height.
pub type Area = [f32; 4];
pub const WHOLE: Area = [0.0, 0.0, 1.0, 1.0];

pub struct Tuner {
    app: String,
    video: Option<VideoWindow>,
    /// The part of the window the picture goes in.
    area: Area,
    source: Source,
    /// The sound track that's been chosen for it, by its key, and the ones there are.
    chosen: Option<String>,
    sounds: Vec<Track>,
    sound_names: Vec<String>,
    sound: Option<usize>,
    session: Option<Session>,
    /// How it shares the TV, which changes with the next channel to be opened.
    share: Share,
    /// What has to have closed before another can be decoded.
    closing: Vec<Closing>,
    state: State,
    /// When the channel was asked for, and when it was last opened.
    asked: Instant,
    opened: Instant,
    playing_since: Option<Instant>,
    tries: usize,
    retry: Option<Instant>,
    /// It's stopped trying.
    given_up: bool,
    /// It turned out to be HLS, whatever its address.
    hls: bool,
    /// Its sound came after it had started without, so it's been opened again for that. Once is enough.
    sound_came: bool,
    /// The TV won't start with its sound, so it's played without.
    silent: bool,
    /// The connection's down, whatever's still on screen.
    dropped: bool,
    format: Option<Format>,
    /// How long after asking the decoder was first given anything, in milliseconds.
    fed: u128,
    /// How long after asking there was a picture.
    pub picture: Option<Duration>,
    said: usize,
    /// How the last opening went, for the tour.
    pub summary: String,
}

/// Why a channel isn't working, for whoever's watching.
fn explain(why: &str) -> String {
    match why.strip_prefix("the server answered ") {
        Some("404") => "The provider says this channel isn't available (404)".into(),
        // Some panels make up their own numbers in the 400s, which all mean no.
        Some(status) if status.len() == 3 && status.starts_with('4') => {
            format!("The provider refused to play this channel ({status})")
        }
        _ => {
            let mut letters = why.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            first + letters.as_str()
        }
    }
}

/// Where a picture goes in part of a window.
fn within(area: Area, picture: (i32, i32), window: (i32, i32)) -> [i32; 4] {
    let (across, down) = (window.0 as f32, window.1 as f32);
    let [x, y, w, h] = [area[0] * across, area[1] * down, area[2] * across, area[3] * down].map(|n| n.round() as i32);
    let [left, top, width, height] = fit(picture, (w, h));
    [x + left, y + top, width, height]
}

/// Where a picture goes in a window this size. SD is stretched to 16:9, as its size doesn't say its shape.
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

impl Tuner {
    pub fn new(window: &Window, app: &str, output: Output) -> Tuner {
        let video = window.open_video().map_err(|e| log!("{e}")).ok();
        let now = Instant::now();
        let tuner = Tuner {
            app: app.into(),
            video,
            area: WHOLE,
            source: Source::default(),
            chosen: None,
            sounds: Vec::new(),
            sound_names: Vec::new(),
            sound: None,
            session: None,
            share: Share { output, ..Share::default() },
            closing: Vec::new(),
            state: State::Off,
            asked: now,
            opened: now,
            playing_since: None,
            tries: 0,
            retry: None,
            given_up: false,
            hls: false,
            sound_came: false,
            silent: false,
            dropped: false,
            format: None,
            fed: 0,
            picture: None,
            said: 0,
            summary: String::new(),
        };
        tuner.place(window);
        tuner
    }

    /// Moves the picture to this part of the window.
    pub fn set_area(&mut self, window: &Window, area: Area) {
        if self.area != area {
            self.area = area;
            self.place(window);
        }
    }

    pub fn area(&self) -> Area {
        self.area
    }

    /// Which of the TV's outputs the next channel's picture goes to.
    pub fn set_output(&mut self, output: Output) {
        self.share.output = output;
    }

    /// How loud it is, up to `LOUDEST`, from now on.
    pub fn set_volume(&self, volume: u8) {
        self.share.volume.store(volume, Ordering::Relaxed);
    }

    /// What's still letting go of the TV's decoder, for another to wait for.
    pub fn closing(&self) -> &[Closing] {
        &self.closing
    }

    /// Has the next channel wait for these to have closed too.
    pub fn wait_for(&mut self, others: &[Closing]) {
        self.closing.extend_from_slice(others);
    }

    /// Puts the picture where it goes, when it or the window changes.
    pub fn place(&self, window: &Window) {
        let Some(video) = &self.video else { return };
        let picture = self.format.as_ref().map_or((1920, 1080), |f| (f.picture.width as i32, f.picture.height as i32));
        let to = within(self.area, picture, window.size());
        match window.place_video(video, picture, to) {
            Ok(()) => log!("video: {}x{} shown at {to:?}", picture.0, picture.1),
            Err(e) => log!("{e}"),
        }
    }

    /// Changes to a channel, with the sound track that's been chosen for it.
    pub fn open(&mut self, source: &Source, chosen: Option<String>) {
        (self.source, self.chosen) = (source.clone(), chosen);
        (self.sounds, self.sound_names, self.sound) = (Vec::new(), Vec::new(), None);
        self.asked = Instant::now();
        self.state = State::Opening;
        (self.tries, self.sound_came, self.silent) = (0, false, false);
        self.hls = is_hls(&source.address);
        self.summary = "never started".into();
        self.start();
    }

    /// The channel's address may have changed. If it isn't working, that's tried straight away.
    pub fn renew(&mut self, source: &Source) {
        if self.source == *source || self.state == State::Off {
            return;
        }
        (self.source, self.hls) = (source.clone(), is_hls(&source.address));
        if matches!(self.state, State::Failed(_)) {
            self.retry = Some(Instant::now());
        }
    }

    fn start(&mut self) {
        self.close();
        (self.retry, self.playing_since, self.format) = (None, None, None);
        (self.dropped, self.given_up, self.said, self.fed, self.picture) = (false, false, 0, 0, None);
        self.opened = Instant::now();
        let window = self.video.as_ref().map(VideoWindow::id).unwrap_or_default();
        // They're kept, for another that's opened now to wait for too.
        self.closing.retain(|closing| !closing.is_over());
        let (app, source, after) = (self.app.clone(), self.source.clone(), self.closing.clone());
        let share = self.share.clone();
        let wanted = match &self.chosen {
            _ if self.silent => Wanted::Nothing,
            Some(key) => Wanted::Like(key.clone()),
            None => Wanted::Usual,
        };
        self.session = Some(if self.hls {
            Session::start(move |closer, tell| lg::play(&source.address, &app, &window, &share, &after, closer, tell))
        } else {
            Session::open(source, wanted, move || decoder::open(app, window, share), after, decoder::TURNS.clone())
        });
    }

    fn close(&mut self) {
        if let Some(session) = self.session.take() {
            self.closing.push(session.close());
        }
    }

    /// Leaves nothing playing.
    pub fn stop(&mut self) {
        self.close();
        (self.state, self.retry, self.given_up) = (State::Off, None, false);
    }

    /// Stops, and waits until the TV has its decoder back.
    pub fn finish(mut self, window: &Window) {
        self.stop();
        self.closing.iter().for_each(Closing::wait);
        if let Some(video) = self.video.take() {
            window.close_video(video);
        }
    }

    /// Whether everything it's had open has closed, so `finish` won't take any time.
    pub fn is_over(&self) -> bool {
        self.session.is_none() && self.closing.iter().all(Closing::is_over)
    }

    /// Drops the connection, for testing.
    pub fn cut(&self) {
        if let Some(session) = &self.session {
            session.cut();
        }
    }

    /// Takes what's happened since last time.
    pub fn update(&mut self, window: &Window, now: Instant) -> Option<Change> {
        let mut change = None;
        // Which of two it is, for the log.
        let tag = if self.share.output == Output::Sub { "sub: " } else { "" };
        while let Some(told) = self.session.as_ref().and_then(Session::next) {
            let after = told.at.saturating_duration_since(self.asked).as_millis();
            match told.news {
                News::Step(step) => {
                    // A stream that goes wrong can say so many times a second.
                    self.said += 1;
                    if self.said <= 200 {
                        let step: String = hide(&step, &self.source.address).chars().take(700).collect();
                        log!("  {tag}{after} ms {step}");
                    }
                }
                News::Sounds(tracks, playing) => {
                    let names: Vec<String> = tracks.iter().map(sound::key).collect();
                    log!("  {tag}{after} ms sound: {} of {}", playing.map_or(0, |i| i + 1), names.join(", "));
                    self.sound_names = languages::names(&tracks);
                    (self.sounds, self.sound) = (tracks, playing);
                }
                News::Format(format) => {
                    log!("  {tag}{after} ms format: {format:?}");
                    self.format = Some(format);
                    self.place(window);
                }
                News::SoundCame => {
                    log!("  {tag}{after} ms its sound has come");
                    if !std::mem::replace(&mut self.sound_came, true) {
                        self.state = State::Opening;
                        self.start();
                    }
                }
                News::SoundStuck => {
                    log!("  {tag}{after} ms it won't start with its sound, so it's opened without");
                    self.silent = true;
                    self.start();
                }
                News::Fed => {
                    log!("  {tag}{after} ms first data fed");
                    self.fed = after;
                }
                News::Playing => log!("  {tag}{after} ms playing"),
                News::Shown => {
                    log!("  {tag}{after} ms first picture shown");
                    let decoding = after.saturating_sub(self.fed);
                    self.picture = Some(Duration::from_millis(after as u64));
                    self.summary = format!("picture after {after} ms ({decoding} decoding)");
                    self.playing_since = Some(now);
                    self.state = State::Playing;
                    change = Some(Change::Picture);
                }
                News::Dropped(why) => {
                    log!("  {tag}{after} ms connection lost: {}", hide(&why, &self.source.address));
                    self.dropped = true;
                }
                News::Resumed(gap) => {
                    log!("  {tag}{after} ms connected again after {} ms", gap.as_millis());
                    self.dropped = false;
                }
                News::Stalled => {
                    log!("  {tag}{after} ms picture stopped");
                    self.state = State::Stalled;
                    change = Some(Change::Trouble);
                }
                News::Moving => {
                    log!("  {tag}{after} ms picture moving again");
                    self.state = State::Playing;
                    change = Some(Change::Picture);
                }
                News::Failed(why) if why == HLS && !self.hls => {
                    log!("  {tag}{after} ms it's HLS: on to LG's player");
                    self.hls = true;
                    self.start();
                }
                News::Failed(why) => {
                    let why = hide(&why, &self.source.address);
                    log!("  {tag}{after} ms FAILED {why}");
                    if self.playing_since.is_some_and(|since| now - since > WORKS) {
                        self.tries = 0;
                    }
                    if self.playing_since.is_none() {
                        self.summary = format!("failed: {why}");
                    }
                    // Trying again won't change what the TV can play. When it's given one channel's decoder to
                    // another, that would only take it back.
                    let shared = self.share.output != Output::Alone;
                    let over = why == decoder::CANT || shared && (why == decoder::TAKEN || self.tries >= TRIES);
                    self.given_up = over;
                    if !over {
                        self.retry = Some(now + Duration::from_millis(WAITS[self.tries.min(WAITS.len() - 1)]));
                        self.tries += 1;
                    }
                    self.state = State::Failed(why);
                    change = Some(Change::Trouble);
                }
            }
        }
        // The TV has frozen it. Closing it can lose the decoder for good, so that isn't done over and over.
        let waited = now.saturating_duration_since(self.asked + Duration::from_millis(self.fed as u64));
        let shared = self.share.output != Output::Alone;
        if shared && self.state == State::Opening && self.fed > 0 && waited > STUCK {
            log!("  {tag}no picture, though it's been fed for {} ms", waited.as_millis());
            self.state = State::Failed("the TV didn't start this channel's picture".into());
            self.given_up = true;
            change = Some(Change::Trouble);
        }
        if self.retry.is_some_and(|at| now >= at) {
            log!("  {tag}opening it again");
            self.start();
        }
        change
    }

    pub fn playing(&self) -> bool {
        self.state == State::Playing
    }

    /// Whether a channel's open, however it's going.
    pub fn on(&self) -> bool {
        self.state != State::Off
    }

    /// Whether anything's about to happen, so it's worth looking often.
    pub fn busy(&self) -> bool {
        !matches!(self.state, State::Playing | State::Off)
    }

    /// What to say about how it's going, if anything.
    pub fn trouble(&self, now: Instant) -> Option<String> {
        match &self.state {
            State::Off | State::Playing => None,
            State::Opening => (now - self.asked > SLOW).then(|| "Connecting…".into()),
            State::Stalled if self.dropped => Some("Reconnecting…".into()),
            State::Stalled => Some("Waiting for the stream…".into()),
            State::Failed(why) if self.given_up => Some(format!("{}.", explain(why))),
            State::Failed(why) => Some(format!("{}. Trying again…", explain(why))),
        }
    }

    /// Whether it's stopped trying to play its channel.
    pub fn given_up(&self) -> bool {
        self.given_up
    }

    /// Whether it can go on as it is with the TV to itself. In surround sound it's better opened again,
    /// as it's been made into stereo, or decoded here at least.
    pub fn goes_on(&self) -> bool {
        let stereo = |format: &Format| format.audio.is_none_or(|(_, sound)| sound.channels <= 2);
        self.share.output != Output::Sub && self.playing() && !self.dropped && self.format.as_ref().is_some_and(stereo)
    }

    /// The names of the sound tracks there are, and which is playing.
    pub fn sounds(&self) -> (&[String], Option<usize>) {
        (&self.sound_names, self.sound)
    }

    /// Plays another of the channel's sound tracks. It's opened again for that, as the TV's decoder is
    /// set up for one. Gives what to remember it by.
    pub fn choose_sound(&mut self, which: usize) -> Option<String> {
        let key = sound::key(self.sounds.get(which)?);
        if self.sound != Some(which) {
            let source = self.source.clone();
            self.open(&source, Some(key.clone()));
        }
        Some(key)
    }

    pub fn format(&self) -> Option<&Format> {
        self.format.as_ref()
    }

    /// How it's going in figures, which LG's own player doesn't give.
    pub fn stats(&self) -> Option<Stats> {
        self.session.as_ref().filter(|_| !self.hls).map(Session::stats)
    }

    /// A few words on the picture and sound.
    pub fn badges(&self) -> Vec<String> {
        let mut badges = self.format.as_ref().map(badges).unwrap_or_default();
        // LG's player doesn't say what the sound is.
        if !self.hls && self.format.as_ref().is_some_and(|f| f.audio.is_none()) {
            badges.push("No sound".into());
        }
        badges
    }
}

fn badges(format: &Format) -> Vec<String> {
    let picture = &format.picture;
    let mut out = Vec::new();
    match picture.height {
        0 => {}
        2000.. => out.push("4K"),
        700.. => out.push("HD"),
        _ => out.push("SD"),
    }
    match picture.colour.map(|c| c.transfer) {
        Some(16) => out.push("HDR"),
        Some(18) => out.push("HLG"),
        _ => {}
    }
    let mut out: Vec<String> = out.into_iter().map(str::to_owned).collect();
    if let Some((codec, sound)) = &format.audio {
        let dolby = matches!(codec, Codec::Ac3 | Codec::Eac3).then_some("Dolby");
        let around = (sound.channels >= 6).then_some("5.1");
        let words: Vec<&str> = dolby.into_iter().chain(around).collect();
        if !words.is_empty() {
            out.push(words.join(" "));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use stream::audio::Sound;
    use stream::video::{Colour, Picture};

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

    #[test]
    fn a_picture_can_be_in_a_corner() {
        let corner = [0.7, 0.05, 0.25, 0.25];
        assert_eq!(within(corner, (1920, 1080), (1920, 1080)), [1344, 54, 480, 270]);
        assert_eq!(within(corner, (1440, 1080), (1920, 1080)), [1404, 54, 360, 270]);
        assert_eq!(within(WHOLE, (1920, 1080), (1884, 1060)), [0, 0, 1884, 1060]);
    }

    #[test]
    fn failures_are_put_plainly() {
        assert_eq!(explain("the server answered 404"), "The provider says this channel isn't available (404)");
        assert_eq!(explain("the server answered 502"), "The server answered 502");
        assert_eq!(explain("the server answered 469"), "The provider refused to play this channel (469)");
        assert_eq!(explain("there's no picture"), "There's no picture");
    }

    #[test]
    fn badges_say_what_the_channel_is() {
        let hdr = Colour { transfer: 16, primaries: 9, matrix: 9, full_range: false };
        let mut format = Format {
            video: Codec::Hevc,
            picture: Picture { width: 3840, height: 2160, colour: Some(hdr), ..Picture::default() },
            mastering: None,
            audio: Some((Codec::Eac3, Sound { channels: 6, rate: 48_000 })),
        };
        assert_eq!(badges(&format), ["4K", "HDR", "Dolby 5.1"]);
        format.picture = Picture { width: 960, height: 540, ..Picture::default() };
        format.audio = Some((Codec::Aac, Sound { channels: 2, rate: 48_000 }));
        assert_eq!(badges(&format), ["SD"]);
    }
}
