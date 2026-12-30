//! Playing a channel with LG's own player, for HLS, which our reader doesn't do yet.

use crate::decoder::{LOUDEST, Share, TURNS};
use platform::tv_player::TvPlayer;
use player::{Closing, Format, News, TURN, Tell, Turn};
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use stream::http::Closer;
use stream::ts::Codec;
use stream::video::Picture;

/// How long it gets to answer a call.
const ANSWER: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_millis(20);

pub fn play(
    address: &str,
    app: &str,
    window: &str,
    share: &Share,
    after: &[Closing],
    closer: &Closer,
    tell: &Tell,
) -> Result<(), String> {
    after.iter().for_each(Closing::wait);
    if closer.is_closed() {
        return Ok(());
    }
    let Some(turn) = TURNS.take(closer) else { return Ok(()) };
    let mut player = TvPlayer::new(app)?;
    player.load(address, window, share.output.name(), share.output.window())?;
    // Until it has a name there's no closing it, so this waits even if it's no longer wanted.
    let media = answer(&player, "load")?;
    let media = media["mediaId"].as_str().ok_or_else(|| format!("the TV's player said {media}"))?;
    player.opened(media)?;
    let result = follow(&player, share, turn, closer, tell);
    if player.unload() {
        let _ = answer(&player, "unload");
    }
    result
}

fn answer(player: &TvPlayer, to: &str) -> Result<Value, String> {
    let asked = Instant::now();
    while asked.elapsed() < ANSWER {
        if let Some(said) = player.next(LOOK).filter(|said| said.to == to) {
            return Ok(said.what);
        }
    }
    Err("the TV's player didn't answer".into())
}

fn follow(player: &TvPlayer, share: &Share, turn: Turn, closer: &Closer, tell: &Tell) -> Result<(), String> {
    let (mut turn, asked) = (Some(turn), Instant::now());
    let mut seen: Vec<String> = Vec::new();
    let mut volume = LOUDEST;
    while !closer.is_closed() {
        if asked.elapsed() > TURN {
            drop(turn.take());
        }
        let wanted = share.volume.load(Ordering::Relaxed);
        if wanted != volume {
            volume = wanted;
            player.set_volume(volume)?;
        }
        let Some(said) = player.next(LOOK) else { continue };
        let Value::Object(events) = &said.what else { continue };
        for (name, value) in events {
            // Some come several times a second: once each is enough for the log.
            if said.to != "event" || !seen.contains(name) {
                tell.step(format!("{name}: {value}"));
                seen.push(name.clone());
            }
            match name.as_str() {
                "videoInfo" => tell.news(News::Format(format(value))),
                "playing" => {
                    drop(turn.take());
                    tell.news(News::Shown);
                }
                "bufferingStart" => tell.news(News::Stalled),
                "bufferingEnd" => tell.news(News::Moving),
                "endOfStream" => return Err("the stream ended".into()),
                "error" => return Err(value["errorText"].as_str().unwrap_or("the TV can't play it").to_owned()),
                _ => {}
            }
        }
    }
    Ok(())
}

fn format(info: &Value) -> Format {
    let side = |name: &str| info[name].as_u64().unwrap_or(0) as u32;
    let codec = info["codec"].as_str().unwrap_or_default().to_uppercase();
    let hevc = codec.contains("265") || codec.contains("HEVC");
    Format {
        video: if hevc { Codec::Hevc } else { Codec::H264 },
        picture: Picture { width: side("width"), height: side("height"), ..Picture::default() },
        mastering: None,
        audio: None,
    }
}
