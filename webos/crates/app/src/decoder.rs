//! LG's Starfish decoder, for our own stream reader.

// On a PC only the tests use most of this.
#![cfg_attr(not(target_arch = "arm"), allow(dead_code))]

use platform::starfish::{self, Starfish};
use player::{Decoder, Event, Fed, Format, Kind, Turns};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, LazyLock, Mutex};
use stream::ts::Codec;

/// How loud a channel is on its own.
pub const LOUDEST: u8 = 100;

/// Ways that two channels' sounds might play together. The TV has one main output for sound, and whichever
/// channel started last took it, which froze the other. Temporary, until one's known to work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The second says it's in a floating window, which in LG's library has no claim on the main output.
    SubFloats,
    BothFloat,
    /// The second asks for its sound not to be made the active one.
    SubInactive,
    /// The second has no sound, which has worked.
    SubSilent,
    /// The second floats, and the TV's own decoders do the sound rather than its processor.
    OwnDecoders,
}

impl Way {
    pub const ALL: [Way; 5] = [Way::SubFloats, Way::BothFloat, Way::SubInactive, Way::SubSilent, Way::OwnDecoders];

    pub fn now() -> Way {
        *WAY.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Has channels that are opened from now on go this way.
    pub fn start(self) {
        *WAY.lock().unwrap_or_else(|e| e.into_inner()) = self;
    }
}

static WAY: Mutex<Way> = Mutex::new(Way::SubFloats);

/// Which of the TV's two video outputs a channel's picture goes to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Output {
    /// It has the TV to itself.
    #[default]
    Alone,
    /// It's one of two. If neither said which, the second would take the first one's place.
    Main,
    Sub,
}

impl Output {
    /// LG's name for it, if it matters which.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Output::Alone => None,
            Output::Main => Some("main_video"),
            Output::Sub => Some("sub_video"),
        }
    }

    /// What LG calls the kind of window it's in, if it isn't the usual.
    pub fn window(self) -> Option<&'static str> {
        let floats = match Way::now() {
            Way::SubFloats | Way::OwnDecoders => self == Output::Sub,
            Way::BothFloat => self != Output::Alone,
            Way::SubInactive | Way::SubSilent => false,
        };
        floats.then_some("floating")
    }
}

/// The TV's decoders, which every channel shares, start one at a time.
pub static TURNS: LazyLock<Turns> = LazyLock::new(Turns::default);

/// How a channel shares the TV with another.
#[derive(Clone)]
pub struct Share {
    /// How loud it is, up to `LOUDEST`. It can change while the channel plays.
    pub volume: Arc<AtomicU8>,
    pub output: Output,
}

impl Default for Share {
    fn default() -> Share {
        Share { volume: Arc::new(LOUDEST.into()), output: Output::Alone }
    }
}

/// The TV's decoder, to show its picture in a video window.
#[cfg(target_arch = "arm")]
pub fn open(app: String, window: String, share: Share) -> Result<Box<dyn Decoder>, String> {
    Ok(Box::new(TvDecoder { starfish: Starfish::new()?, app, window, share, volume: LOUDEST, events: None }))
}

/// Something that keeps time as the TV's would, so the rest can be tried on a PC.
#[cfg(not(target_arch = "arm"))]
pub fn open(_app: String, _window: String, _share: Share) -> Result<Box<dyn Decoder>, String> {
    Ok(Box::new(pretend::Pretend::default()))
}

struct TvDecoder {
    starfish: Starfish,
    app: String,
    window: String,
    share: Share,
    /// How loud it's been told to be.
    volume: u8,
    events: Option<Sender<Event>>,
}

fn sound(codec: Codec, channels: u8, rate: u32) -> (&'static str, Option<(&'static str, Value)>) {
    let khz = f64::from(rate) / 1000.0;
    match codec {
        Codec::Aac => (
            "AAC",
            Some(("aacInfo", json!({ "channels": channels, "frequency": khz, "format": "adts", "profile": 2 }))),
        ),
        Codec::Eac3 => ("AC3 PLUS", Some(("ac3PlusInfo", json!({ "channels": channels, "frequency": khz })))),
        // MPEG sound too, which has been made into it by now.
        _ => ("AC3", None),
    }
}

/// What it fails with for MPEG-2, which webOS 5.6.2's player has no name for when it's an app that feeds it.
pub const CANT: &str = "this channel's picture is MPEG-2, which the TV can't play from an app";

/// What it fails with when the TV has given its decoders to another channel, as there are only so many.
pub const TAKEN: &str = "the TV can't decode both of these channels at once";
/// Part of what the player says then.
const BY_POLICY: &str = "released by policy";

/// What the player wants to know before it takes a stream. `None` for video it can't take.
///
/// On webOS 5.6.2 the picture starts 0.45 to 0.5 seconds after the first data. Only the kind of
/// transmission "WEBRTC" is quicker, but it plays as fast as it's fed. PLAN.md lists what else was tried.
fn payload(format: &Format, app: &str, window: &str, share: &Share, any_size: bool) -> Option<Value> {
    let video = match format.video {
        Codec::H264 => "H264",
        Codec::Hevc => "H265",
        _ => return None,
    };
    let picture = &format.picture;
    let mut contents = json!({
        "codec": { "video": video },
        "esInfo": {
            "ptsToDecode": 0,
            "seperatedPTS": true,
            "pauseAtDecodeTime": true,
            "videoWidth": picture.width,
            "videoHeight": picture.height,
        },
        "format": "RAW",
        "provider": app,
    });
    if let Some((frames, seconds)) = picture.rate {
        contents["esInfo"]["videoFpsValue"] = frames.into();
        contents["esInfo"]["videoFpsScale"] = seconds.into();
    }
    if let Some((codec, about)) = format.audio {
        let (name, details) = sound(codec, about.channels, about.rate);
        contents["codec"]["audio"] = name.into();
        if let Some((key, value)) = details {
            contents[key] = value;
        }
    }
    // The TV sets this much of its decoders aside. One on its own might turn into any size, but two only
    // fit if they ask for no more than they need.
    let (width, height, frames) = match any_size {
        true => (3840, 2160, 60),
        false => (
            picture.width,
            picture.height,
            picture.rate.map_or(60, |(frames, seconds)| frames.div_ceil(seconds.max(1))),
        ),
    };
    let mut all = json!({ "args": [{
        "mediaTransportType": "BUFFERSTREAM",
        "option": {
            "appId": app,
            "windowId": window,
            "needAudio": format.audio.is_some(),
            "queryPosition": false,
            "transmission": { "contentsType": "LIVE" },
            "adaptiveStreaming": { "maxWidth": width, "maxHeight": height, "maxFrameRate": frames },
            "externalStreamingInfo": {
                "contents": contents,
                "streamQualityInfo": true,
                "streamQualityInfoNonFlushable": true,
                "streamQualityInfoCorruptedFrame": true,
                "bufferingCtrInfo": {
                    "preBufferByte": 0,
                    "bufferMinLevel": 0,
                    "bufferMaxLevel": 0,
                    "qBufferLevelVideo": 0,
                    "qBufferLevelAudio": 0,
                    "srcBufferLevelVideo": { "minimum": 0, "maximum": 8 * 1024 * 1024 },
                    "srcBufferLevelAudio": { "minimum": 0, "maximum": 2 * 1024 * 1024 },
                },
            },
        },
    }]});
    if let Some(output) = share.output.name() {
        let option = &mut all["args"][0]["option"];
        option["avSink"] = json!({ "videoSink": { "type": output } });
        if let Some(kind) = share.output.window() {
            option["windowType"] = kind.into();
        }
        // The TV can mix a few sounds that are decoded this way, and otherwise plays Dolby as it is.
        option["useSoftwareAudioDecoder"] = (Way::now() != Way::OwnDecoders).into();
        match Way::now() {
            Way::SubInactive if share.output == Output::Sub => option["audioActivate"] = false.into(),
            Way::SubSilent if share.output == Output::Sub => option["needAudio"] = false.into(),
            _ => {}
        }
    }
    Some(all)
}

/// The HDR details, for a stream that gives them. The TV may fail on HDR without the screen's.
fn hdr(format: &Format) -> Option<Value> {
    let (m, colour) = (format.mastering?, format.picture.colour?);
    let kind = match colour.transfer {
        16 => "HDR10",
        18 => "HLG",
        _ => return None,
    };
    Some(json!({
        "hdrType": kind,
        "sei": {
            "displayPrimariesX0": m.primaries[0].0, "displayPrimariesY0": m.primaries[0].1,
            "displayPrimariesX1": m.primaries[1].0, "displayPrimariesY1": m.primaries[1].1,
            "displayPrimariesX2": m.primaries[2].0, "displayPrimariesY2": m.primaries[2].1,
            "whitePointX": m.white.0, "whitePointY": m.white.1,
            "minDisplayMasteringLuminance": m.darkest,
            "maxDisplayMasteringLuminance": m.brightest,
            "maxContentLightLevel": m.brightest_content,
            "maxPicAverageLightLevel": m.brightest_average,
        },
        "vui": {
            "transferCharacteristics": colour.transfer,
            "colorPrimaries": colour.primaries,
            "matrixCoeffs": colour.matrix,
            "videoFullRangeFlag": colour.full_range,
        },
    }))
}

impl TvDecoder {
    /// Asks the TV for a decoder, with room for its picture to become any size or not.
    fn ask(&mut self, format: &Format, events: &Sender<Event>, any_size: bool) -> Result<(), String> {
        let payload = payload(format, &self.app, &self.window, &self.share, any_size).ok_or(CANT)?;
        self.events = Some(events.clone());
        let (events, shared) = (events.clone(), self.share.output != Output::Alone);
        self.starfish.load(&payload.to_string(), move |event| {
            let _ = events.send(match event {
                starfish::Event::Loaded => Event::Loaded,
                starfish::Event::Playing => Event::Playing,
                starfish::Event::At(time) => Event::At(time),
                starfish::Event::Shown(more) => Event::Shown(more),
                starfish::Event::Buffer => return,
                starfish::Event::Failed(why) if why.contains(BY_POLICY) && shared => Event::Failed(TAKEN.into()),
                starfish::Event::Failed(why) => Event::Failed(why),
                starfish::Event::Dropped(more) => Event::Dropped(more),
                starfish::Event::Other { kind, number, text } => Event::Said(format!("news {kind}: {number} {text}")),
            });
        })?;
        if let Some(hdr) = hdr(format) {
            self.starfish.set_hdr(&hdr.to_string());
        }
        Ok(())
    }
}

impl Decoder for TvDecoder {
    fn load(&mut self, format: &Format, events: Sender<Event>) -> Result<(), String> {
        let alone = self.share.output == Output::Alone;
        let asked = self.ask(format, &events, alone);
        if asked.is_ok() || !alone || format.picture.height > 1088 {
            return asked;
        }
        // Something else has some of the TV's decoders, but there may be enough for just this.
        let _ = events.send(Event::Said("refused, so it's asked for no more room than it needs".into()));
        self.starfish = Starfish::new()?;
        self.ask(format, &events, false)
    }

    fn play(&mut self) {
        self.starfish.play();
    }

    fn feed(&mut self, kind: Kind, time: i64, data: &[u8]) -> Fed {
        let volume = self.share.volume.load(Ordering::Relaxed);
        if volume != self.volume {
            self.volume = volume;
            let went = if self.starfish.set_volume(volume) { "is" } else { "wouldn't go to" };
            if let Some(events) = &self.events {
                let _ = events.send(Event::Said(format!("its volume {went} {volume}")));
            }
        }
        let kind = if kind == Kind::Video { 1 } else { 2 };
        match self.starfish.feed(kind, time, data) {
            starfish::Fed::Taken => Fed::Taken,
            starfish::Fed::Full => Fed::Full,
            starfish::Fed::Refused(why) => Fed::Refused(why),
        }
    }

    fn unload(&mut self) {
        self.starfish.unload();
    }
}

#[cfg(not(target_arch = "arm"))]
mod pretend {
    use super::{Decoder, Event, Fed, Format, Kind, Sender};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::time::{Duration, Instant};

    #[derive(Default)]
    pub struct Pretend {
        events: Option<Sender<Event>>,
        /// The time it's showing, and the last it was given.
        at: Arc<AtomicI64>,
        fed: Arc<AtomicI64>,
        done: Arc<AtomicBool>,
    }

    impl Decoder for Pretend {
        fn load(&mut self, _: &Format, events: Sender<Event>) -> Result<(), String> {
            events.send(Event::Loaded).map_err(|e| e.to_string())?;
            self.events = Some(events);
            Ok(())
        }

        fn play(&mut self) {
            let Some(events) = self.events.clone() else { return };
            let (at, fed, done) = (self.at.clone(), self.fed.clone(), self.done.clone());
            std::thread::spawn(move || {
                let mut last = Instant::now();
                while !done.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                    let passed = std::mem::replace(&mut last, Instant::now()).elapsed().as_nanos() as i64;
                    let (now, end) = (at.load(Ordering::Relaxed), fed.load(Ordering::Relaxed));
                    if end > now {
                        at.store((now + passed).min(end), Ordering::Relaxed);
                        let _ = events.send(Event::At(at.load(Ordering::Relaxed)));
                    }
                }
            });
        }

        fn feed(&mut self, _: Kind, time: i64, _: &[u8]) -> Fed {
            if time > self.at.load(Ordering::Relaxed) + 1_000_000_000 {
                return Fed::Full;
            }
            self.fed.fetch_max(time, Ordering::Relaxed);
            Fed::Taken
        }

        fn unload(&mut self) {
            self.done.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stream::audio::Sound;
    use stream::video::Picture;

    #[test]
    fn the_player_is_told_what_the_stream_is() {
        let mut format = Format {
            video: Codec::Hevc,
            picture: Picture { width: 3840, height: 2160, rate: Some((50, 1)), ..Picture::default() },
            mastering: None,
            audio: Some((Codec::Eac3, Sound { channels: 6, rate: 48_000 })),
        };
        let said = payload(&format, "app", "_Window_Id_1", &Share::default(), true).unwrap();
        let option = &said["args"][0]["option"];
        let contents = &option["externalStreamingInfo"]["contents"];
        assert_eq!(option["windowId"], "_Window_Id_1");
        assert_eq!(contents["codec"], json!({ "video": "H265", "audio": "AC3 PLUS" }));
        assert_eq!(contents["ac3PlusInfo"], json!({ "channels": 6, "frequency": 48.0 }));
        assert_eq!(contents["esInfo"]["videoFpsValue"], 50);

        format.audio = Some((Codec::MpegAudio, Sound { channels: 2, rate: 48_000 }));
        let said = payload(&format, "app", "w", &Share::default(), true).unwrap();
        let contents = &said["args"][0]["option"]["externalStreamingInfo"]["contents"];
        assert_eq!(contents["codec"]["audio"], "AC3");

        format.audio = None;
        format.picture = Picture { width: 1280, height: 720, rate: Some((30_000, 1001)), ..Picture::default() };
        let said = payload(&format, "app", "w", &Share::default(), true).unwrap();
        assert_eq!(said["args"][0]["option"]["needAudio"], false);
        assert_eq!(hdr(&format), None);

        // Sharing the TV, it asks for no more than it needs.
        let option = |share: &Share| {
            payload(&format, "app", "w", share, share.output == Output::Alone).unwrap()["args"][0]["option"].clone()
        };
        let most = json!({ "maxWidth": 3840, "maxHeight": 2160, "maxFrameRate": 60 });
        assert_eq!(option(&Share::default())["adaptiveStreaming"], most);
        assert_eq!(option(&Share::default())["avSink"], Value::Null);
        let sub = option(&Share { output: Output::Sub, ..Share::default() });
        assert_eq!(sub["adaptiveStreaming"], json!({ "maxWidth": 1280, "maxHeight": 720, "maxFrameRate": 30 }));
        assert_eq!(sub["avSink"]["videoSink"]["type"], "sub_video");
        assert_eq!(sub["windowType"], "floating");
        assert_eq!(option(&Share { output: Output::Main, ..Share::default() })["windowType"], Value::Null);

        format.video = Codec::Mpeg2;
        assert!(payload(&format, "app", "w", &Share::default(), true).is_none());
    }
}
