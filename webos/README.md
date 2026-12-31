# Tellycine for LG webOS

A native Live TV app for rooted LG TVs, written in Rust, with a focus on speed. It plays channels, with a guide, a channel list, categories and favourites, two channels at once in multi-view, and playlists are added from a phone. The [plan](PLAN.md) has how it's made and what's been measured.

![The guide, with the channel still playing in the corner](screenshots/guide.jpg)

| | |
| --- | --- |
| ![The banner over the picture](screenshots/banner.jpg) | ![The channel list over the picture](screenshots/channels.jpg) |
| ![Two channels at once](screenshots/multi-view.jpg) | ![A channel's options](screenshots/options.jpg) |

These were made on a PC, so the lettering differs a little from a TV's, and with made-up channels. The pictures are from [Big Buck Bunny](https://peach.blender.org) (© 2008 Blender Foundation, www.bigbuckbunny.org) and [Sintel](https://durian.blender.org) (© Blender Foundation, durian.blender.org), cropped and with the app over them, under [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).

## Installing
You need a [rooted](https://www.webosbrew.org/rooting/) LG TV, and a computer on the same network that can log in to it as `root` over SSH with a key. It's been tried on an OLED GX (2020) with webOS 5.6. On Windows, run these in Git Bash:

```bash
curl -fLO https://raw.githubusercontent.com/harborsyntax/tellycine/main/webos/tools/deploy.sh
bash deploy.sh <the TV's address> 0.3.0
```

That downloads the version you ask for from the [releases](https://github.com/harborsyntax/tellycine/releases?q=webos), checks it, installs it and opens it. The app is then on the TV's home screen. The `.ipk` in the release is an ordinary webOS package, so other ways of installing one should work too, but haven't been tried.

To update, install the new version the same way. Playlists, favourites and settings are kept in `/media/developer/io.github.harborsyntax.tellycine`, and stay there if you uninstall the app. To have them gone too, choose **Remove all data** in Settings first.

## Playlists
The first time it opens, the app shows a code to scan. That opens a page on your phone, served by the TV itself, where you add an Xtream login, an M3U link or a playlist file. Both have to be on the same network. A playlist is tried before it's added, so a mistake is told on the phone. To change a playlist's address or login, add it again with the same name.

Later, that's under **Settings**, with everything else about playlists:

- **Playlists:** how each is doing, **Categories to show**, **Refresh now** and **Remove**. A category without a tick is hidden everywhere: the guide, lists, favourites, and changing channel by number or CH+ and CH−. It stays hidden when the playlist's refreshed, and new categories are shown.
- **Add from phone.** The page only works while its address is on the TV.
- **Keep the guide for** 1 to 7 days.
- **Channel logos** in the guide and the channel list. A channel without one shows its initials.
- **Stats for nerds:** the picture, sound, connection and memory, over the picture.
- **Remove all data:** everything the app keeps on the TV, playlists and logins included. The app then closes, and starts from nothing the next time.

The guide comes from the provider: from the login, or the link the playlist gives. Other guide links can be used instead, or as well. The app reads a playlist again when it's more than a day old, and a guide when it's more than 12 hours old, giving way to whatever's playing.

Protected (DRM) channels don't play, including those the Android app unlocks with ClearKey keys from the playlist.

### From a computer
Playlists can also go in `playlists.txt`, beside `deploy.sh` on the computer you install from. One a line, any of these ways:

```
My provider = http://example.com/get.php?username=me&password=secret&type=m3u_plus
Another = http://example.com:8080 me secret
With its own guide = http://example.com:8080 me secret http://example.com/guide.xml.gz
```

`deploy.sh` copies it to the TV each time, and the app adds or changes those playlists when the file has changed. Taking a line out doesn't remove a playlist: that's done on the TV. Git ignores the file, and the app keeps addresses and logins out of its log. While there are no playlists, `channels.txt` can list single channels to test with (`name = address`).

## Remote
| Key | While watching | In the guide and channel list |
| --- | --- | --- |
| Up and down | Next and previous channel in the list you chose from | Moves, faster the longer it's held |
| CH+ and CH− | The same | A page up or down |
| Left | Channel list | Earlier programme, then categories, then settings |
| Right | Guide | Later programme. From the channel list, the guide |
| Guide | Guide | Back to the picture. From the channel list, the guide |
| OK | Shows or hides the banner | Watches the channel, or says what's on later |
| OK, held | What's on, favourites, multi-view, sound track, stats and settings | What's on, favourites and multi-view |
| Numbers | Goes to that channel, after a pause or OK | The same |
| Blue | Back to the previous channel | |
| Back | Closes the banner, then opens the guide | Categories, then twice to leave. Closes the channel list |
| Back, held | Twice to leave | Back to the picture, from anywhere in them or the settings |

The categories start with the playlists, if there's more than one. Choose one for just its own categories and channels. In **All playlists**, categories with the same name are one. **Sort and filter** puts the categories, the channels or both in order of name, and can leave out channels that have nothing in the guide. CH+ and CH− go through channels in the same order. It's all remembered.

A sound track is remembered for its channel.

The pointer works too: it highlights, a click is OK, and the wheel goes up and down.

## Multi-view
Two channels at once, from the same playlist or different ones. Two is as many as the TV has room for.

- **Start it** by holding OK while watching and choosing **Multi-view**, then picking the other channel in the guide. Or hold OK on a channel in the guide or channel list, and choose **Multi-view with** the one that's on. Back leaves the guide without changing anything.
- **Arrows** move between the channels, and **OK** opens the highlighted one's options. The names and the highlight fade after a few seconds, and any key brings them back.
- **Sound** is on or off for each, so both can be heard, and **Volume** goes from 10 to 100%. **Only this channel's sound** turns the other's off. The first channel starts with its sound on, and the second with it off.
- **Layout:** **Side by side**, **Side column** (one big, with the other small beside it) or **Bottom row** (with it below). **Enlarge** makes the small one big. The layout is remembered.
- **Change channel** (or the Guide key) opens the guide to pick another in its place. **Remove from multi-view** leaves room to add one.
- **Back** goes on with the channel that's heard, and **Watch full screen** with the one you choose.

Each channel is a connection to its provider. When a playlist only allows one at a time, both can't come from it. Two channels up to full HD should always fit, but the TV may not have room for two in 4K.

## Building
On Linux (x86-64), with [rustup](https://rustup.rs), CMake and Python 3:

```bash
tools/setup.sh   # once: gets the webOS SDK and builds SDL, in ~/webos-sdk (or $WEBOS_SDK)
tools/build.sh   # out/tellycine.ipk
```

`cargo test` and `cargo run` work on a PC too, with SDL2 installed (`libsdl2-dev`): the app opens in a window, without the parts that need the TV.

## Layout
[CODE.md](CODE.md) goes through how it works and why, for anyone reviewing it.

| Path | Contents |
| --- | --- |
| `crates/platform` | The window, OpenGL ES, the remote's keys and what the TV offers. The LG parts are only in builds for the TV. |
| `crates/app` | The app. |
| `crates/phone` | The page that phones add playlists from, and the small web server behind it. |
| `crates/player` | Plays one channel: reads it on one thread, reconnecting when it drops, and feeds the TV's decoder on another. Makes Dolby Digital of MPEG Layer II sound, which the TV doesn't take. |
| `crates/playlists` | Reads M3U and Xtream playlists and XMLTV guides, as the Android app does. |
| `crates/store` | The SQLite database, and refreshing playlists and guides into it. |
| `crates/stream` | HTTP, MPEG-TS, and reading what the video and sound are. `tests/data` holds short streams made with ffmpeg. |
| `crates/ui` | Draws text and boxes. |
| `homebrew` | The listing for Homebrew Channel, not sent yet. |
| `ipk` | `appinfo.json`, icons and splash screen (made from `branding/` by `tools/icons.js`). |
| `screenshots` | The pictures above, which the Homebrew Channel listing uses too. |
| `tools` | Set-up, building, the libraries' licences, the manifest for Homebrew Channel, and installing on a TV: `deploy.sh`, from a computer that reaches it, takes a release's version or a test build that `publish-test-build.sh` has put on the `webos-builds` branch. |

### Releasing
The version is in `Cargo.toml` and `ipk/appinfo.json`; `build.sh` checks they match. To release, change it in both, run `cargo check` so that `Cargo.lock` follows, and say what's new in `release-notes/v<version>.md`. The [webOS workflow](../.github/workflows/webos.yml) tests and builds every change, and publishes `webos-v<version>` when a new version reaches `main`. These releases are never marked "latest": Android TVs update from the address of the latest one. So the manifest Homebrew Channel reads for the newest version is in a release of its own, `webos-latest`.

The log is `tellycine.log` beside the program on the TV, started again each time the app opens. The one before is kept as `tellycine.last.log`.

## Licence
[MIT](../LICENSE), like the rest of Tellycine. The libraries it's built with have their own, which are in the package as `LICENSES.txt`.
