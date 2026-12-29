//! Playing with our own stream reader and LG's Starfish decoder.

use crate::channels::{Channel, hide};
use crate::log;
use crate::play::{Playback, place};
use platform::starfish::{self, Starfish};
use platform::window::{VideoWindow, Window};
use player::{Closing, Decoder, Event, Fed, Format, Kind, News, Session};
use serde_json::{Value, json};
use std::sync::mpsc::Sender;
use std::time::Instant;
use stream::ts::Codec;

struct TvDecoder {
    starfish: Starfish,
    app: String,
    window: String,
    trial: usize,
}

/// Settings of LG's player to compare, for how soon the first picture appears. The first is what's
/// used otherwise.
pub const TRIALS: [&str; 7] = [
    "as usual",
    "no kind of transmission",
    "transmission WEBRTC",
    "low delay mode",
    "not paused at decode time",
    "small buffers",
    "no sound",
];

fn change(payload: &mut Value, trial: usize) {
    let option = &mut payload["args"][0]["option"];
    match trial {
        1 => {
            option.as_object_mut().map(|o| o.remove("transmission"));
        }
        2 => option["transmission"]["contentsType"] = "WEBRTC".into(),
        3 => option["lowDelayMode"] = true.into(),
        4 => option["externalStreamingInfo"]["contents"]["esInfo"]["pauseAtDecodeTime"] = false.into(),
        5 => {
            let sizes = &mut option["externalStreamingInfo"]["bufferingCtrInfo"];
            sizes["srcBufferLevelVideo"] = json!({ "minimum": 1, "maximum": 1024 * 1024 });
            sizes["srcBufferLevelAudio"] = json!({ "minimum": 1, "maximum": 32 * 1024 });
        }
        _ => {}
    }
}

fn sound(codec: Codec, channels: u8, rate: u32) -> (&'static str, Option<(&'static str, Value)>) {
    let khz = f64::from(rate) / 1000.0;
    match codec {
        Codec::Aac => (
            "AAC",
            Some(("aacInfo", json!({ "channels": channels, "frequency": khz, "format": "adts", "profile": 2 }))),
        ),
        Codec::Eac3 => ("AC3 PLUS", Some(("ac3PlusInfo", json!({ "channels": channels, "frequency": khz })))),
        _ => ("AC3", None),
    }
}

/// What the player wants to know before it takes a stream. `None` for video it can't take.
fn payload(format: &Format, app: &str, window: &str) -> Option<Value> {
    let video = match format.video {
        Codec::H264 => "H264",
        Codec::Hevc => "H265",
        Codec::Mpeg2 => "MPEG2",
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
    Some(json!({ "args": [{
        "mediaTransportType": "BUFFERSTREAM",
        "option": {
            "appId": app,
            "windowId": window,
            "needAudio": format.audio.is_some(),
            "queryPosition": false,
            "transmission": { "contentsType": "LIVE" },
            "adaptiveStreaming": { "maxWidth": 3840, "maxHeight": 2160, "maxFrameRate": 60 },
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
    }]}))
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

impl Decoder for TvDecoder {
    fn load(&mut self, format: &Format, events: Sender<Event>) -> Result<(), String> {
        let mut format = format.clone();
        if self.trial == 6 {
            format.audio = None;
        }
        let format = &format;
        let mut payload = payload(format, &self.app, &self.window).ok_or("this kind of video can't be decoded yet")?;
        change(&mut payload, self.trial);
        self.starfish.load(&payload.to_string(), move |event| {
            let _ = events.send(match event {
                starfish::Event::Loaded => Event::Loaded,
                starfish::Event::Playing => Event::Playing,
                starfish::Event::At(time) => Event::At(time),
                starfish::Event::Shown(more) => Event::Shown(more),
                starfish::Event::Buffer => return,
                starfish::Event::Failed(why) => Event::Failed(why),
                starfish::Event::Dropped => Event::Said("a picture was dropped".into()),
                starfish::Event::Other { kind, number, text } => Event::Said(format!("news {kind}: {number} {text}")),
            });
        })?;
        if let Some(hdr) = hdr(format) {
            self.starfish.set_hdr(&hdr.to_string());
        }
        Ok(())
    }

    fn play(&mut self) {
        self.starfish.play();
    }

    fn feed(&mut self, kind: Kind, time: i64, data: &[u8]) -> Fed {
        if kind == Kind::Audio && self.trial == 6 {
            return Fed::Taken;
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

pub struct OwnPlay {
    app: String,
    video: VideoWindow,
    session: Option<Session>,
    closing: Option<Closing>,
    current: usize,
    asked: Instant,
    playing: bool,
    status: String,
    picture: String,
    /// How long after asking the decoder was first given anything, in milliseconds.
    fed: u128,
    said: usize,
    trial: usize,
}

impl OwnPlay {
    pub fn new(window: &Window, app: &str) -> Result<OwnPlay, String> {
        let video = window.open_video()?;
        place(window, &video, (1920, 1080));
        Ok(OwnPlay {
            app: app.into(),
            video,
            session: None,
            closing: None,
            current: 0,
            asked: Instant::now(),
            playing: false,
            status: String::new(),
            picture: String::new(),
            fed: 0,
            said: 0,
            trial: 0,
        })
    }
}

impl Playback for OwnPlay {
    fn start(&mut self, index: usize, channels: &[Channel]) {
        self.asked = Instant::now();
        self.stop();
        self.current = index;
        self.status = "Opening...".into();
        self.said = 0;
        log!("channel {}: {}, {}", index + 1, channels[index].name, TRIALS[self.trial]);
        let (app, window, trial) = (self.app.clone(), self.video.id(), self.trial);
        let decoder = move || -> Result<Box<dyn Decoder>, String> {
            Ok(Box::new(TvDecoder { starfish: Starfish::new()?, app, window, trial }))
        };
        self.session = Some(Session::open(channels[index].address.clone(), decoder, self.closing.take()));
    }

    fn stop(&mut self) {
        self.playing = false;
        if let Some(session) = self.session.take() {
            self.closing = Some(session.close());
        }
    }

    fn update(&mut self, window: &Window, channels: &[Channel]) -> bool {
        let mut changed = false;
        while let Some(told) = self.session.as_ref().and_then(Session::next) {
            changed = true;
            let after = told.at.saturating_duration_since(self.asked).as_millis();
            match told.news {
                News::Step(step) => {
                    // A stream that goes wrong can say so many times a second.
                    self.said += 1;
                    if self.said <= 200 {
                        let step: String = hide(&step, &channels[self.current]).chars().take(700).collect();
                        log!("  {after} ms {step}");
                    }
                }
                News::Format(format) => {
                    log!("  {after} ms format: {format:?}");
                    let p = &format.picture;
                    let scan = if p.interlaced { "interlaced" } else { "progressive" };
                    let rate = p.rate.map_or(0.0, |(n, d)| f64::from(n) / f64::from(d));
                    self.picture = format!("{}x{} {scan} {rate} fps {:?}", p.width, p.height, format.video);
                    place(window, &self.video, (p.width as i32, p.height as i32));
                }
                News::Fed => {
                    log!("  {after} ms first data fed");
                    self.fed = after;
                }
                News::Playing => log!("  {after} ms playing"),
                News::Shown => {
                    log!("  {after} ms first picture shown");
                    self.playing = true;
                    let decoding = after.saturating_sub(self.fed);
                    self.status = format!("Picture after {after} ms ({decoding} decoding), {}", self.picture);
                }
                News::Failed(why) => {
                    let why = hide(&why, &channels[self.current]);
                    log!("  {after} ms FAILED {why}");
                    self.status = format!("Failed: {why}");
                    self.playing = false;
                }
            }
        }
        changed
    }

    fn trial(&mut self, number: usize) {
        self.trial = number;
    }

    fn playing(&self) -> bool {
        self.playing
    }

    fn status(&self) -> &str {
        &self.status
    }

    fn finish(mut self: Box<Self>, window: &Window) {
        self.stop();
        if let Some(closing) = self.closing.take() {
            closing.wait();
        }
        window.close_video(self.video);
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
        let said = payload(&format, "app", "_Window_Id_1").unwrap();
        let option = &said["args"][0]["option"];
        let contents = &option["externalStreamingInfo"]["contents"];
        assert_eq!(option["windowId"], "_Window_Id_1");
        assert_eq!(contents["codec"], json!({ "video": "H265", "audio": "AC3 PLUS" }));
        assert_eq!(contents["ac3PlusInfo"], json!({ "channels": 6, "frequency": 48.0 }));
        assert_eq!(contents["esInfo"]["videoFpsValue"], 50);

        format.audio = None;
        let said = payload(&format, "app", "w").unwrap();
        assert_eq!(said["args"][0]["option"]["needAudio"], false);
        assert_eq!(hdr(&format), None);
    }
}
