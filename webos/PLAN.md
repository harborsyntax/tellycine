# Tellycine for LG webOS: plan

A native Live TV app for rooted LG TVs, starting with the OLED GX (2020, webOS 5). It lives in `webos/` and is built, versioned and released separately from the Android app.

**Status:** milestone 0 is done. In milestone 1, both ways of playing work on the GX with real SD, HD and 4K HDR channels. Still to do: judge them by eye and ear, try interlaced channels and MPEG Layer II sound, and choose.

**The GX it's tested on:** webOS 5.6.2 (build 5.6.2-21, firmware 04.64.00), rooted, board O20. Linux 4.4 on 64-bit ARM with 32-bit programs, C library 2.28, and 2.6 GB of memory with about 560 MB free. So memory matters: other apps have most of it.

**Found on the GX so far:**
- **Rust works** on its Linux 4.4, including threads and networking.
- **The first frame is up in 0.24 to 0.36 seconds** from the program starting.
- **Graphics:** Mali-G51, OpenGL ES 3.2, on a 4K panel that reports 120 Hz. The drawing test ran at 60 frames a second with none missed, with nothing playing.
- **The remote:** arrows, OK, Back, numbers, CH+/CH−, Guide, the colours, Play and Pause all reach the app. Home stays the TV's.
- **LG's own player works from the app** with only a video window's name and the address. It reports the picture's size, shape, frame rate and formats.
- **LG's player library loads inside the app's sandbox**, with everything we need except changing the sound format while playing. Changing to a channel with a different sound format means reloading the player.
- **The window isn't always 1920×1080.** This TV runs ScreenShrink, which hides damaged edges of the panel by shrinking the picture, and apps get a 1884×1060 window. The layout stretches to the window, and video has to stay inside it too.

## Decisions

| Question | Decision | Why |
| --- | --- | --- |
| Language | **Rust** | See below |
| Video | The TV's hardware decoder, through LG's Starfish player library, fed by our own stream reader | Control over channel changes, buffering and headers |
| Interface | OpenGL ES, drawn by us at 1080p over the video | No browser, no toolkit start-up; 60 fps is realistic |
| Window and remote | webOS build of SDL2 | Handles LG's window, video hole and remote keys |
| Target | Rooted TVs. Developer Mode is not a goal | Its apps are removed after 1,000 hours unless renewed |
| First version | Live TV only | As asked |

## Why Rust rather than C++

Speed doesn't separate them. The TV's hardware decodes the video either way, and how fast the app feels depends on its design (below), not on the compiler. What does separate them:

- **It's proven on LG TVs.** Płyń, a native Plex client, is almost all Rust with SDL2 and OpenGL ES. It supports webOS 4 and later, reports 60 fps on a 2019 set, and has played video on an LG CX with webOS 5.6.2-21, the same build as our GX.
- **The app reads untrusted data all day:** playlists, guides and broadcast streams, often malformed. In C++ a parsing mistake is a crash or worse. In Rust it's normally an error we handle.
- **Threads.** Network, stream reading, guide import and drawing all run at once. Rust catches most data-sharing mistakes when compiling.
- **One tool** builds, tests and fetches libraries, on a PC and for the TV.

LG's player is a C++ class with no C interface, but no C++ was needed: Rust looks its functions up by their C++ names and calls them directly. Other webOS versions may name them differently, or return text differently, so each needs checking.

**Checked on the GX:** Rust's documentation asks for Linux 4.15 and glibc 2.27 for this ARM target. The GX has glibc 2.28 but only Linux 4.4, and a Rust program runs there all the same. If a later problem comes from that, the fallback is C++ with the same design.

**Not chosen:** a web app (what most LG apps are; slower, and little control over the stream), or reusing the Kotlin code (there's no Java runtime on the TV, and Kotlin/Native doesn't fit its 32-bit ARM variant).

## What makes it feel like native live TV

These are targets to measure against on the GX, not promises:

| Action | Target |
| --- | --- |
| Press a key → something changes on screen | 50 ms |
| CH+ → the new channel's name, number and programme | 50 ms |
| CH+ → picture | Under 1 second on a typical HD channel |
| Open the app → picture on the last channel | 2 seconds |
| Return to the app when it's still in memory | 0.5 seconds |
| Guide scrolling | 60 fps, no dropped frames |

How:

- **The banner never waits for the stream.** Channels and what's on now and next are held in memory, so the banner appears immediately and the picture follows.
- **Quick presses don't open every channel.** Holding CH+ moves the banner; the stream opens once you pause.
- **The player stays open between channels** where the formats allow, instead of being torn down and rebuilt. Kodi has to reload it on webOS 5 when the sound format changes, so that case will be slower.
- **Playback starts on the first complete picture** with a small buffer that grows while you watch.
- **Nothing is drawn when nothing changes.** Full-screen TV uses almost no processor time.
- **Refreshes give way to playback**, as in Android 1.20.1: slow downloads and rests between batches while a channel plays.
- **OLED care:** the guide and other still screens dim after a few minutes without a key press.

Part of every channel change belongs to the provider: connecting, then waiting for the next complete picture in the stream. The app logs each stage separately, so we can see which part is ours.

## Playback

There are two ways to play a stream on webOS 5, and both go to the same hardware decoder:

| | A. Our reader feeds the TV | B. Give the TV the address |
| --- | --- | --- |
| How | We download and split the stream, then pass video and sound to Starfish | LG's own player (`com.webos.media`) does everything |
| Used by | Kodi, on webOS 5 and later | Płyń's experimental mode, seen working on a CX |
| For | Fast changes, our own buffering and reconnects, user agent and referrer, full stats | Far less code |
| Against | More to write | Little control. One test on webOS 4.5 took about 1.2 seconds from load to playing |

**Measured on the GX** with three real channels (960×540 HEVC, 1080p H.264 and 4K HEVC HDR10 with Dolby Atmos, all 50 pictures a second), changing from one to the next:

| | SD | HD | 4K |
| --- | --- | --- | --- |
| A: until the first picture is shown | 1.0 s | 1.0 to 1.4 s | 1.2 s |
| A: of which the decoder | 0.6 s | 0.6 s | 0.6 s |
| B: until LG's player says it's playing | 1.0 s | 1.2 s | 1.6 s |

- **The two aren't measured alike.** In A, the decoder says it's playing about half a second before the first picture. B may do the same, and doesn't report its first picture. A's figures are to the nearest 0.2 seconds, as that's how often the decoder reports.
- **In A, the provider takes 0.3 to 0.5 seconds**, for a redirect and then the stream.
- **The first channel after opening the app takes longer** (1.4 to 3.1 seconds in A), partly while LG's library loads. Loading it while connecting, using the channel's format from last time, should hide most of that.
- **The provider sends 40 to 50 seconds of video at once**, so both ways start that far behind live. A can choose where in it to start; B can't. The app holds at most 24 MB of it.
- **The decoder's 0.6 seconds could be 0.2.** Its low-latency setting (`contentsType` `WEBRTC`) shows a picture that soon, but doesn't keep time: it plays as fast as it's fed. The app would have to feed it at the right speed. Low delay mode, smaller buffers, not pausing at the decode time and leaving out the sound made no difference.

**Recommendation: A.** Milestone 1 tries both on the GX with real channels, so the choice rests on measurements. B stays as the fallback.

Formats to handle in A:

- **Containers:** MPEG-TS over HTTP first, then HLS.
- **Video:** H.264, HEVC (including HDR10 and HLG) and MPEG-2.
- **Sound:** AAC, Dolby Digital and Dolby Digital Plus go to the TV. MPEG Layer II, common on UK SD channels, isn't in Kodi's list for this player, so we decode it ourselves.
- **Interlaced channels** (1080i, 576i): left to the TV's own deinterlacer. This needs early testing: on Android, splitting interlaced frames into fields froze the picture while the sound carried on.

## First version

**In:** Xtream and M3U playlists (more than one), XMLTV guides, categories, favourites, CH+/CH−, number entry, back to the previous channel, now/next banner, channel list over the picture, guide grid with the picture still playing, sound track choice, Add from phone (QR code), automatic refresh, start on the last channel, Stats for nerds.

**Later:** catch-up, subtitles and teletext, search, Sports Hub, multi-view, recordings, movies and series. Catch-up details are stored from the start, so adding it won't need a new import.

The remote works as in the [Android TV app](../docs/Android-TV.md), plus LG's Guide and colour keys and the Magic Remote's pointer and wheel.

## Code layout

```
webos/
  crates/
    core/              M3U, Xtream and XMLTV readers, guide matching
    store/             SQLite database, refreshes
    stream/            HTTP, MPEG-TS, HLS, buffering
    player/            channel changes, reconnects, timings
    ui/                drawing, text, focus, screens
    platform/          window, remote, Starfish and LG's own player; on a PC, just a window
    app/
  ipk/                 appinfo.json, icons
  tools/               set-up, deploy, logs
```

- **From the Android app:** about 1,100 lines of `core` matter for Live TV (M3U, Xtream, XMLTV, guide matching, guide addresses). They're rewritten in Rust **along with their tests**, so both apps read playlists the same way.
- **Only `platform` knows about LG.** Everything else runs and is tested on a PC and in CI.
- **Libraries:** SQLite and TLS are built in. The TV's OpenSSL on webOS 5 is 1.0.2, which has no TLS 1.3.

## Milestones

Each one ends with something to try on the TV. The riskiest parts come first.

| | Builds | Done when |
| --- | --- | --- |
| **0. On the TV** | Toolchain, an empty Rust app in an IPK, a transparent window, remote key logging | It opens from the LG home screen and logs every key on the remote |
| **1. Picture** | One stream, played both ways (A and B) | HD, 4K, interlaced and SD channels tested, timings recorded, A or B chosen |
| **2. Zapping** | Playlists, CH+/CH−, numbers, previous channel, banner, reconnecting | Usable for everyday channel hopping; targets measured |
| **3. Guide** | Guide import, grid, channel list, categories, favourites | Scrolls at 60 fps with a channel playing and a guide importing |
| **4. Everyday use** | Add from phone, settings, automatic refresh, resume, start with the TV (optional) | You can use it for a week without a PC |
| **5. Release** | CI, IPK on GitHub, docs | 0.1.0 installed from GitHub |

## Testing on the TV

Builds are made in the cloud and installed from a PC on the same network as the TV:

1. `tools/build.sh` builds and packs the app.
2. `tools/publish-test-build.sh` puts it on the `webos-builds` branch, which only ever holds the latest one.
3. `tools/deploy.sh`, run on the PC, downloads it, checks it, installs it over SSH, opens it and shows its log.

Test channel addresses go in `channels.txt` beside `deploy.sh` on the PC, one `name = address` a line. Git ignores it, as addresses contain logins, and the app keeps them out of its log. Without the file it plays two public test streams.

## Effects on the Android app

- **Releases:** webOS releases are tagged `webos-v0.1.0` and **never marked "latest"**. The Downloader address (`releases/latest/download/tellycine.apk`) follows the latest release, so a webOS one there would break Android TV updates.
- **CI:** a separate workflow for `webos/`. The Android and Release workflows ignore changes there.
- **Google Play:** not affected.

## Risks

| Risk | What we do about it |
| --- | --- |
| LG's player library is undocumented and varies by webOS version | Milestone 1 comes before any interface work |
| Rust asks for a newer Linux than the GX has (4.15, against 4.4) | It runs, including threads and networking. C++ is the fallback |
| Channel changes are slow when formats differ | Measure in milestone 1; keep the player open where formats match |
| An LG update could remove root | Keep automatic updates off. LG has patched the known methods in current webOS 5 firmware |
| Licences: Płyń is GPL-3.0, Kodi GPL-2.0 or later, SS4S LGPL-3.0, and Tellycine has no licence file | Learn from them, copy no code |

## Sources

- [Płyń](https://github.com/plyn-tv/plyn) and its notes on [LG's own player](https://github.com/plyn-tv/plyn/blob/main/docs/uri-mode.md)
- Kodi's [webOS build guide](https://github.com/xbmc/xbmc/blob/master/docs/README.webOS.md) and [webOS player](https://github.com/xbmc/xbmc/blob/master/xbmc/cores/VideoPlayer/MediaPipelineWebOS.cpp)
- webOS Homebrew: [native media](https://www.webosbrew.org/develop/guides/native/media), [remote](https://www.webosbrew.org/develop/guides/native/remote), [TLS libraries](https://www.webosbrew.org/develop/guides/crypto), [Developer Mode](https://www.webosbrew.org/devmode)
- [webOS SDK builds](https://github.com/openlgtv/buildroot-nc4/releases) and [SDL for webOS](https://github.com/webosbrew/SDL-webOS)
- LG: [formats on webOS TV 5.0](https://webostv.developer.lge.com/develop/specifications/video-audio-50)
- [Rust platform support](https://doc.rust-lang.org/nightly/rustc/platform-support.html)
