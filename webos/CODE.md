# How the webOS app works

A guide for anyone reviewing the code: what happens, where, and why it's done that way. [PLAN.md](PLAN.md) has the measurements behind the decisions. There are about 20,000 lines, tests included. Every file starts by saying what it's for.

## One channel, from its address to the screen

This is the heart of the app. Follow it in this order:

1. **The remote:** `app/zap.rs` decides which channel to change to and when. Holding CH+ moves the banner at once, but a channel is only opened after a pause of 0.4 seconds, so providers aren't sent a connection for every one that's passed.
2. **Opening it:** `app/tuner.rs` keeps one channel playing. It starts a `Session`, and starts another if that fails, waiting longer each time (0.5 to 15 seconds).
3. **Reading it:** `player/reader.rs` connects with `stream/http.rs`, and `stream/ts.rs` splits the stream into pictures and sound. Up to 24 MB waits in memory. If the server hangs up, it connects again and carries on from the same picture, so a short break doesn't show.
4. **What it is:** `stream/video.rs` and `stream/audio.rs` read the picture's size and the kind of sound from the stream itself. Providers' labels are often wrong.
5. **Playing it:** `player/lib.rs` feeds the TV's decoder, which `app/decoder.rs` sets up and `platform/starfish.rs` calls. The picture appears in a video window behind the app's own, which is see-through where there's nothing to draw.

The first four know nothing of LG. That's what lets them be tested on a PC.

## What runs at once

| Thread | Does | Why it's separate |
| --- | --- | --- |
| Main | The remote, the state of every screen, drawing | Only it changes what's shown, so there's nothing to lock |
| Two for each channel playing | One reads the stream, one feeds the decoder | A slow network mustn't hold up the picture |
| Sound, in multi-view only | Decodes one channel's sound and plays it | See [below](#why-its-done-this-way) |
| Refresh | Playlists, then guides | A guide can take a minute |
| Guide and logos | Read what's about to be on screen | Drawing never waits for storage or the network |
| Saver | Writes settings and favourites | A refresh can hold the database for a while |
| Phone page | Serves it, only while its address is on screen | |

They talk by sending messages. Each loop of the main thread (`watch` in `app/main.rs`) takes in what's arrived, works out what the screen should show, and draws only if that's changed.

## The parts

| Crate | Worth looking at |
| --- | --- |
| `playlists` | `m3u.rs`, `xtream.rs`, `xmltv.rs`: read whatever sense can be made of messy files. `matcher.rs`: which guide channel goes with which playlist channel. The same rules and tests as the Android app |
| `store` | `lib.rs`: the database. A refresh is saved all at once or not at all. `guide.rs`: each guide goes into a new file that then takes the old one's place. `pace.rs`: refreshes rest three quarters of the time while something plays |
| `stream` | `http.rs`: a small HTTP client that times each step. `ts.rs`: splitting the stream |
| `player` | `lib.rs`: starting, sound that comes late or has a clock of its own, and when a channel counts as stopped |
| `platform` | Everything that touches LG's software |
| `ui` | `canvas.rs`: gathers a frame's text and boxes and draws them together. `fonts.rs`: the TV's own fonts, which aren't in the package |
| `phone` | The page for phones and its small web server |
| `app` | One file for how each screen behaves and one for how it looks: `browse` and `views`, `settings` and `settings_view`, `multi` and `multi_view` |

The behaviour files take the time as a value rather than asking the clock. So tests can hold a key for three seconds without waiting for it.

## Why it's done this way

- **Rust, not a web app:** quick to open, and full control of the stream. A mistake in reading a malformed guide or stream is normally an error to handle rather than a memory fault.
- **Our own stream reader, not LG's player:** it changes channel faster (0.8 to 1 second for most, against 1.0 to 1.6), hides short breaks, and can say what's happening. LG's player is still used for HLS, which the reader doesn't do yet.
- **LG's decoder is looked up by its C++ names:** it has no C interface or documentation. If a TV's are different, the channel fails with a message that says which one is missing.
- **A channel alone asks for 4K decoders whatever its size:** it might change size while playing. In multi-view each asks for its real size, or two wouldn't fit.
- **Multi-view plays the sound itself:** the TV gives its main sound output to the last player that starts, and the other freezes. So its players get pictures only. The sound is decoded with the FFmpeg that's already on the TV, sent to the TV's mixer, and moved if it's more than 25 ms from the picture.
- **MPEG Layer II sound becomes Dolby Digital:** many broadcasts use it, and it didn't play when given to the TV's decoder.
- **SQLite and TLS are built in:** the TV's own versions are old and differ between TVs.

## The risky parts

**`unsafe` code** is where Rust can't check memory use. It's all in `platform`, apart from drawing calls and mapping font files in `ui`. Each has a `SAFETY` note saying why it's sound. The ones to read closest:

- `starfish.rs` calls a C++ class whose size and functions come from the SDK's header.
- `avcodec.rs` describes the start of FFmpeg's structures by hand, so it only accepts the versions those are right for.
- `luna.rs` gets answers from the TV's services on their own threads.

**Logins.** Playlist addresses usually contain them.

- They're in a folder that's closed to the TV's other users (`folder` in `app/library.rs`), but they aren't encrypted.
- `playlists/private.rs` takes addresses and logins out of anything logged or shown.
- The phone page's address has a random code in it, and works only while it's on screen. It's plain HTTP, so someone else on the same network could read what's sent.
- HTTPS certificates are checked. Many providers only offer HTTP, and those logins travel unencrypted, as in any player.

**Sent to providers:** the app says it's VLC unless the playlist gives another name, as some providers turn away players they don't know. The app contacts only the addresses in your playlists: there's no tracking or crash reporting.

## What it changes on the TV

- **Its own folder,** `/media/developer/app.tellycine.webos`: playlists, guides, logos and settings. It outlives the app, as an update replaces everything else. **Remove all data** deletes it (`erase` in `app/library.rs`).
- **The TV's list of inputs,** only if **Start with the TV** is turned on (`platform/startup.rs`).
- **Nothing else.** It has no start-up script, asks for no root access while running, and doesn't write to the TV's system.

## What isn't known

- It's been tried on one TV, an OLED GX with webOS 5.6.
- Not tried there: Start with the TV, choosing between sound tracks, 4K in multi-view, changing a channel in multi-view, and interlaced channels.
- MPEG-2 channels can't be played, and on a few channels the sound is out of step with the picture.

## Checking it yourself

```bash
cargo test                                   # everything that doesn't need a TV
cargo clippy --all-targets -- -D warnings    # common mistakes
cargo run                                    # the app in a window, without the TV's video
tools/build.sh                               # the package for the TV
```

To see whether a test means anything, break what it's about and run it again. For example, change `SETTLE` in `app/zap.rs`, or `REST` in `store/pace.rs`.
