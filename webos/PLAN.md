# Tellycine for LG webOS: plan

A native Live TV app for rooted LG TVs, starting with the OLED GX (2020, webOS 5). It lives in `webos/` and is built, versioned and released separately from the Android app.

**Status:** milestones 0 and 1 are done. Milestones 2 and 3 are built and measured, and in use with a full playlist and guide. Milestone 4 is on the TV: playlists have been added from a phone and removed on the TV, and guides of 13 to 31 MB were read while a channel played without dropping a picture. Sound that's MPEG plays too. Playlists to choose from in the guide, sorting, filtering, hiding categories and holding Back to go back to the picture are on it too: the TV gives the app a held Back as its Exit key once it's asked to. A channel has played for an hour without dropping a picture. Still to try there is choosing between sound tracks. Milestone 5 is version 0.1.0. Version 0.2.0 adds [channel logos](#channel-logos) and [two channels at once](#several-channels-at-once). Version 0.3.0 gets it ready for [Homebrew Channel](#homebrew-channel).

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

| Action | Target | Measured on the GX |
| --- | --- | --- |
| Press a key → something changes on screen | 50 ms | 2 to 12 ms to draw it, 25 ms at worst, plus the screen's own delay |
| CH+ → the new channel's name, number and programme | 50 ms | The same |
| CH+ → picture | Under 1 second on a typical HD channel | 0.75 to 0.88 s for all 8 on a real playlist. On the test channels, 0.83 to 0.94 s for 9 of 12, and 1.0 to 1.5 s for the others |
| Open the app → picture on the last channel | 2 seconds | 1.5 s, with 6,849 channels |
| Return to the app when it's still in memory | 0.5 seconds | 0.8 s. The decoder alone takes nearly 0.5 s |
| Guide scrolling | 60 fps, no dropped frames | 50 fps with a 50 fps channel playing, 8 frames of 3,518 late. The TV slows its display to match the channel, so that's as fast as it goes |

The app used 96 MB while playing, with 6,849 channels loaded. Reading those from the provider and saving them took 1.1 seconds. In 12 minutes of one 4K channel, no pictures were dropped. The first guide, 12.9 MB compressed with 207,511 programmes, took 46 seconds to download and import while a channel played and the guide scrolled. One picture was dropped in those 70 seconds. It takes 30 MB of storage. When the connection was cut on purpose, it was back after 2.4 seconds and the picture never stopped.

How:

- **The banner never waits for the stream.** Channels and what's on now and next are held in memory, so the banner appears immediately and the picture follows.
- **Quick presses don't open every channel.** Holding CH+ moves the banner; the stream opens once you pause.
- **A dropped connection doesn't show** while there's video waiting. The app connects again and carries on from the same picture.
- **The player stays open between channels** where the formats allow, instead of being torn down and rebuilt. Kodi has to reload it on webOS 5 when the sound format changes, so that case will be slower.
- **Playback starts on the first complete picture** with a small buffer that grows while you watch.
- **Nothing is drawn when nothing changes.** Full-screen TV uses almost no processor time.
- **Refreshes give way to playback**, as in Android 1.20.1: slow downloads and rests between batches while a channel plays.
- **OLED care:** the guide closes after 5 minutes without a key press, and the channel list after 30 seconds.

Part of every channel change belongs to the provider: connecting, then waiting for the next complete picture in the stream. The app logs each stage separately, so we can see which part is ours.

## Playback

There are two ways to play a stream on webOS 5, and both go to the same hardware decoder:

| | A. Our reader feeds the TV | B. Give the TV the address |
| --- | --- | --- |
| How | We download and split the stream, then pass video and sound to Starfish | LG's own player (`com.webos.media`) does everything |
| Used by | Kodi, on webOS 5 and later | Płyń's experimental mode, seen working on a CX |
| For | Fast changes, our own buffering and reconnects, user agent and referrer, full stats | Far less code |
| Against | More to write | Little control. One test on webOS 4.5 took about 1.2 seconds from load to playing |

**Chosen: A**, after comparing both on the GX with real channels. It looked better by eye, and changing channel is quick:

| Channel | First picture after | Of which the provider | Of which the decoder |
| --- | --- | --- | --- |
| 4K HEVC, HDR10, Dolby Atmos, 50 fps | 0.84 s | 0.23 s | 0.50 s |
| 1080p HEVC, 50 fps | 0.85 to 0.98 s | 0.26 to 0.38 s | 0.48 s |
| 720p H.264, 50 fps | 0.84 to 0.88 s | 0.20 to 0.32 s | 0.46 to 0.50 s |
| 540p H.264, 25 fps | 1.33 s | 0.77 s | 0.48 s |
| The first after opening the app (4K) | 1.57 s | 0.82 s | 0.54 s |

No pictures were dropped. B took 1.0 to 1.6 seconds to say it was playing, on an earlier set of channels, and doesn't say when its first picture appears.

- **The provider's time** covers a redirect and then the stream, so it's two connections.
- **The first channel after opening** has taken up to 3 seconds, partly while LG's library loads. Loading it while connecting should hide some of that.
- **The provider sends 10 to 45 seconds of video at once**, so playback starts that far behind live. We can choose where in it to start. The app holds at most 24 MB of it.
- **The decoder's half second is LG's.** Its low-latency setting (`contentsType` `WEBRTC`) shows a picture in 0.2 seconds, but plays as fast as it's fed. Pacing it ourselves would save about 0.3 seconds and risk uneven motion, so it's left as a later experiment.
- **Settings that made no difference:** `lowDelayMode`, smaller buffers, `pauseAtDecodeTime` off, no sound, `showPrerollFrame`, `videoRenderQueueThreshold`, `useCurrentTimeWithSystemClock`, `forcedPrerollOnPause` and `timeStampMode`.
- **Not tested on the TV:** interlaced channels, as there were none to try. **Not supported yet:** joined-up Arabic writing, and HLS, which goes to LG's player (B) by itself, without a choice of sound track.
- **MPEG Layer II sound is made into Dolby Digital by the app**, as Kodi does, and that plays on the TV. Plain samples were tried first and seemed to stop its player starting, but no sound was reaching it at the time (see the next note), so they might work too.
- **Labels can be wrong.** This provider's tables say H264 and AAC for channels whose picture is MPEG-2 or whose sound is MPEG, so the app goes by what's in them. Read as H264, MPEG-2 gives nonsense sizes (16×80 on Channel 4 +1), and the TV then shows nothing. Read as MPEG-2 the TV refuses it: its player's library names H264, H265, MPEG4, VP9 and others for what an app feeds it, but not MPEG-2. So the app says it can't be played. Ways round it would be LG's own player, given the stream with its labels put right, or decoding it in the app. Neither has been tried.
- **Sound can be on a clock of its own.** On Channel 5 +1 its times are nine and a half minutes behind the picture's. The TV's player waits for sound that goes with the first picture, so without it nothing's shown at all. The app lines such sound up by what it's sent with, allowing for two things. Sound is usually sent with a picture that's 90 to 190 ms later. And ffmpeg, which providers pass channels on with, holds back whichever's later by ten seconds when the times are far apart (measured with ffmpeg itself), so the pictures without their sound are left out. On the TV the sound was still 8 to 10 seconds ahead. ffmpeg holds it back by another ten seconds each time a channel's passed on (measured: 10, 20 and 30 for one, two and three times), so this one has probably been passed on twice, and the app allows for that. The stream doesn't say how many times, so a channel that's been passed on once or three times would be ten seconds out. It opens as soon as there's 20 seconds of the stream, or after four seconds with less moved. If a channel won't start with MPEG sound, it's opened again without it.
- **Sound is known by what it is, not its label.** One UK channel says its sound is plain AAC and sends something else. AAC in the broadcast wrapper (LATM) is unwrapped by the app, and that's also still to be heard on the TV. Sound that can't be recognised is described in the log.
- **Changing sound track opens the channel again**, as webOS 5 can't change its decoder's sound format while playing.
- **Closing the app makes the TV fall back to its last input.** A device there can wake and take the screen again, a few seconds after the app is reopened. The app waits in the background and carries on when it's back in front.

## First version

**In:** Xtream and M3U playlists (more than one), XMLTV guides, categories (sorted, filtered or hidden), favourites, CH+/CH−, number entry, back to the previous channel, now/next banner, channel list over the picture, guide grid with the picture still playing, sound track choice, Add from phone (QR code), automatic refresh, start on the last channel, Stats for nerds.

**Later:** catch-up, subtitles and teletext, search, Sports Hub, multi-view, recordings, movies and series. Catch-up details are stored from the start, so adding it won't need a new import.

The remote works as in the [Android TV app](../docs/Android-TV.md), plus LG's Guide and colour keys and the Magic Remote's pointer and wheel.

## Code layout

```
webos/
  crates/
    playlists/         M3U, Xtream and XMLTV readers, guide matching
    store/             SQLite database, refreshes
    stream/            HTTP, MPEG-TS, HLS, buffering
    player/            channel changes, reconnects, timings
    phone/             the page for phones, and its web server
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
| **4. Everyday use** | Add from phone, settings, automatic refresh, resume | You can use it for a week without a PC |
| **5. Release** | CI, IPK on GitHub, docs | 0.1.0 installed from GitHub |

## After the first version

### Channel logos

In the guide and the channel list, with a setting to turn them off. They're fetched in the background, made small once and kept on the TV. On the GX, going through the guide with a channel playing runs at 50 frames a second (its picture rate) with and without them, and no picture was dropped. Of the first 500, 498 loaded.

### Several channels at once

What the GX (webOS 5.6.2) did in a test with four clips at 50 pictures a second:

| Tried | What happened |
| --- | --- |
| Two, one asked for as `main_video` and the other as `sub_video` (`option.avSink.videoSink.type`) | **Both play** at 50 a second with none dropped, first pictures after 0.65 s |
| Two, without saying which | The second takes the first one's place |
| Three or four | Refused, or one of those playing is stopped |
| `graphic` | Never starts. It's LG's name for decoding H.264 on the processor |
| Two, with room for 4K each | Both stop: 4K at 60 takes every HEVC decoder |

- **Two is what the hardware shows.** There are two video outputs, main and sub, and a third picture has nowhere to go.
- **Decoders are counted too.** There are four: up to 720p takes one, 1080p two, and 4K two to four. So each channel has to ask for its own size, not 4K as one alone does.
- **A third and fourth** would have to be decoded by the processor. That hasn't been tried, and it's unlikely to keep up with HD at 50 pictures a second.
- **Sound:** the TV has one main output for the sound of its players (`main_sound`). The last to start takes it, and the other is told it's disconnected (news 10002, code 16) and freezes, picture and all. Both channels having sound is what stopped one of them the first time multi-view was on the TV; in the test above only one clip had any. These were tried, and changed nothing: a `floating` window type for one or both, `audioActivate: false`, and `needAudio: false` while still naming the sound.
- **`useSoftwareAudioDecoder`** isn't used, though it lets the TV mix sounds. Once a player has had it, the TV refuses every player that asks for a sound decoder of its own until the app is closed. That's what stopped every channel after multi-view.

**Multi-view** is built for two on that basis, with the Android app's layouts and options.

- **The app plays both sounds itself.** The players are only given the pictures, and not told there's any sound. It's decoded with the TV's own copy of FFmpeg (`libavcodec.so.58`, an LGPL build that's loaded from the TV and not shipped) and goes to PulseAudio, which the TV mixes its apps with. So both can be heard, each with its volume, and turning one on or off is immediate.
- **It's kept in step** with the time the player gives for the picture. Sound that's more than 25 ms off on average is moved. Here, with a real mixer and a pretend player, it came out within 10 ms of the picture.
- **Starting it opens the first channel again,** for the main output and with only the decoders it needs, as one alone sets nearly all of them aside. The second waits for that. Until the second has been picked, the first plays on.
- **Leaving it** doesn't open the channel again if it's on the main output with stereo sound. One on the sub output has to be.
- **A channel that fails** is tried three more times, then left until it's asked for, as opening it for ever could cost the other its connection. If the TV gives one's decoders to the other, it isn't tried again by itself.
- **HLS channels** are played by LG's own player, sound included, so two of those at once would still stop each other.
- **On the GX,** with two 1080p channels at 50 pictures a second, one with AAC sound and one with Dolby Digital Plus: both played for two minutes with sound from both and none of the 3,472 pictures each had shown by the last count dropped. First pictures came about a second after starting it. The sound was moved once, by 27 ms, and was then within 8 ms on average. Channels alone still opened afterwards.
- **Not tried on the TV yet:** a 4K channel in multi-view, changing one of the two, and two HLS channels.

### Homebrew Channel

To be listed there, the app has to meet its [rules](https://www.webosbrew.org/develop/guides/publishing/rules/) and what its [app repository](https://github.com/webosbrew/apps-repo) asks for.

- **Licence:** MIT.
- **Manifest:** every release has one, and the newest is always at `releases/download/webos-latest/`. The repository's own lint passes with it, and only asks for screenshots.
- **Which TVs:** its compatibility checker finds the libraries the app is linked to on every version from 1.2 to 11.2. That says nothing of whether LG's player works the same there, so only webOS 5 is claimed until others are tried.
- **What's left behind:** nothing runs at start-up and the TV's system isn't changed. The folder with playlists and settings outlives the app, as updates replace the app's own, and **Remove all data** clears it. Checked on the GX by uninstalling 0.2.0: apart from that folder, all that was left was the TV's own sandbox for the app, `/var/palm/jail/<ID>`, holding a 464 KB cache of the TV's media software.
- **ID:** it has to be under a domain that's ours or our GitHub name, and can't change once it's listed. So after 0.2.0 it went from `app.tellycine.webos` to `io.github.harborsyntax.tellycine`, which the TV takes for a different app.
- **No starting with the TV:** the setting for it, which put the app on the TV's list of inputs, was removed after 0.2.0. It was never tried, and it would have been the only thing the app changed outside its own folder.
- **Screenshots:** in `screenshots/`, with made-up channels and Blender's open films, which are free to show.
- **Still to do:** installing it through Homebrew Channel, and sending the listing in `homebrew/`.

## Testing on the TV

Builds are made in the cloud and installed from a PC on the same network as the TV:

1. `tools/build.sh` builds and packs the app.
2. `tools/publish-test-build.sh` puts it on the `webos-builds` branch, which only ever holds the latest one.
3. `tools/deploy.sh`, run on the PC with the commit and checksum that printed, downloads it, checks it, installs it over SSH, opens it and shows its log.

Playlists, or single test channels, go in a file beside `deploy.sh`: see the [README](README.md#playlists).

## Effects on the Android app

- **Releases:** webOS releases are tagged `webos-v0.1.0` and **never marked "latest"**. The Downloader address (`releases/latest/download/tellycine.apk`) follows the latest release, so a webOS one there would break Android TV updates.
- **CI:** a [separate workflow](../.github/workflows/webos.yml) for `webos/`, which also makes the releases. The Android and Release workflows ignore changes there.
- **Google Play:** not affected.

## Risks

| Risk | What we do about it |
| --- | --- |
| LG's player library is undocumented and varies by webOS version | Milestone 1 comes before any interface work |
| Rust asks for a newer Linux than the GX has (4.15, against 4.4) | It runs, including threads and networking. C++ is the fallback |
| Channel changes are slow when formats differ | They aren't: under a second between formats, unless the provider is slow |
| An LG update could remove root | Keep automatic updates off. LG has patched the known methods in current webOS 5 firmware |
| Licences: Płyń is GPL-3.0, Kodi GPL-2.0 or later, SS4S LGPL-3.0, and Tellycine is MIT | Learn from them, copy no code |

## Sources

- [Płyń](https://github.com/plyn-tv/plyn) and its notes on [LG's own player](https://github.com/plyn-tv/plyn/blob/main/docs/uri-mode.md)
- Kodi's [webOS build guide](https://github.com/xbmc/xbmc/blob/master/docs/README.webOS.md) and [webOS player](https://github.com/xbmc/xbmc/blob/master/xbmc/cores/VideoPlayer/MediaPipelineWebOS.cpp)
- webOS Homebrew: [native media](https://www.webosbrew.org/develop/guides/native/media), [remote](https://www.webosbrew.org/develop/guides/native/remote), [TLS libraries](https://www.webosbrew.org/develop/guides/crypto), [Developer Mode](https://www.webosbrew.org/devmode)
- [webOS SDK builds](https://github.com/openlgtv/buildroot-nc4/releases) and [SDL for webOS](https://github.com/webosbrew/SDL-webOS)
- LG: [formats on webOS TV 5.0](https://webostv.developer.lge.com/develop/specifications/video-audio-50)
- [Rust platform support](https://doc.rust-lang.org/nightly/rustc/platform-support.html)
