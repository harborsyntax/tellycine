//! Playing an address with LG's own player, the `com.webos.media` service. It fetches, splits and
//! decodes the stream itself, and puts the picture in a video window behind the app's.

use crate::luna::{Luna, Subscription};
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const SERVICE: &str = "luna://com.webos.media";

/// What the player says.
#[derive(Debug)]
pub struct Said {
    /// The call it answers, or "event".
    pub to: &'static str,
    pub what: Value,
}

pub struct TvPlayer {
    luna: Luna,
    app: String,
    sender: Sender<Said>,
    receiver: Receiver<Said>,
    /// The stream that's open, by the service's name for it.
    media: Option<(String, Option<Subscription>)>,
}

impl TvPlayer {
    pub fn new(app: &str) -> Result<TvPlayer, String> {
        let (sender, receiver) = channel();
        Ok(TvPlayer { luna: Luna::open()?, app: app.to_owned(), sender, receiver, media: None })
    }

    fn answer(&self, to: &'static str) -> impl FnMut(String) + Send + 'static {
        let sender = self.sender.clone();
        move |text| {
            let what = serde_json::from_str(&text).unwrap_or(Value::String(text));
            let _ = sender.send(Said { to, what });
        }
    }

    /// Asks for an address, to be shown in a video window that's already open, on one of the TV's video
    /// outputs if it matters which. The answer to "load" carries the name to give `opened`.
    pub fn load(&self, address: &str, window: &str, output: Option<&str>, kind: Option<&str>) -> Result<(), String> {
        let mut option = json!({ "appId": self.app, "windowId": window });
        if let Some(output) = output {
            option["avSink"] = json!({ "videoSink": { "type": output } });
        }
        if let Some(kind) = kind {
            option["windowType"] = kind.into();
        }
        let payload = json!({ "uri": address, "type": "media", "payload": { "option": option } });
        self.luna.call(&format!("{SERVICE}/load"), &payload.to_string(), self.answer("load"))
    }

    /// Follows a stream the service has opened, and starts it.
    pub fn opened(&mut self, media: &str) -> Result<(), String> {
        let payload = json!({ "mediaId": media }).to_string();
        let events = self.luna.subscribe(&format!("{SERVICE}/subscribe"), &payload, self.answer("event"))?;
        self.media = Some((media.to_owned(), Some(events)));
        self.luna.call(&format!("{SERVICE}/play"), &payload, self.answer("play"))
    }

    /// How loud the open stream is among whatever else is playing, from 0 to 100.
    pub fn set_volume(&self, volume: u8) -> Result<(), String> {
        let Some(media) = self.media() else { return Ok(()) };
        let payload = json!({ "mediaId": media, "volume": volume }).to_string();
        self.luna.call(&format!("{SERVICE}/setVolume"), &payload, self.answer("setVolume"))
    }

    /// Closes the open stream. False if there isn't one, so nothing will answer.
    pub fn unload(&mut self) -> bool {
        let Some((media, events)) = self.media.take() else { return false };
        if let Some(events) = events {
            self.luna.end(events);
        }
        let payload = json!({ "mediaId": media }).to_string();
        self.luna.call(&format!("{SERVICE}/unload"), &payload, self.answer("unload")).is_ok()
    }

    /// The service's name for the open stream.
    pub fn media(&self) -> Option<&str> {
        self.media.as_ref().map(|(media, _)| media.as_str())
    }

    /// The next thing it says, waiting up to `wait` for it.
    pub fn next(&self, wait: Duration) -> Option<Said> {
        self.receiver.recv_timeout(wait).ok()
    }
}
