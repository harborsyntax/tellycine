# Tellycine for LG webOS

A native Live TV app for rooted LG TVs, in Rust. It plays channels, with a guide, a channel list, categories and favourites, and playlists are added from a phone. See the [plan](PLAN.md).

## Playlists
The first time it opens, the app shows a code to scan. That opens a page on your phone, served by the TV itself, where you add an Xtream login, an M3U link or a playlist file. Both have to be on the same network. A playlist is tried before it's added, so a mistake is told on the phone. To change a playlist's address or login, add it again with the same name.

Later, that's under **Settings**, with everything else about playlists:

- **Playlists:** how each is doing, **Categories to show**, **Refresh now** and **Remove**. A category without a tick is hidden everywhere: the guide, lists, favourites, and changing channel by number or CH+ and CH−. It stays hidden when the playlist's refreshed, and new categories are shown.
- **Add from phone.** The page only works while its address is on the TV.
- **Keep the guide for** 1 to 7 days.
- **Start with the TV:** puts the app on the TV's list of inputs, so the TV can come back on to it. Not yet tried on a TV.
- **Stats for nerds:** the picture, sound, connection and memory, over the picture.

The guide comes from the provider: from the login, or the link the playlist gives. Other guide links can be used instead, or as well. The app reads a playlist again when it's more than a day old, and a guide when it's more than 12 hours old, giving way to whatever's playing.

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
| OK, held | What's on, favourites, sound track, stats and settings | What's on, and favourites |
| Numbers | Goes to that channel, after a pause or OK | The same |
| Blue | Back to the previous channel | |
| Back | Closes the banner, then opens the guide | Categories, then twice to leave. Closes the channel list |
| Back, held | Twice to leave | Back to the picture, from anywhere in them or the settings |

The categories start with the playlists, if there's more than one. Choose one for just its own categories and channels. In **All playlists**, categories with the same name are one. **Sort and filter** puts the categories, the channels or both in order of name, and can leave out channels that have nothing in the guide. CH+ and CH− go through channels in the same order. It's all remembered.

A sound track is remembered for its channel.

The pointer works too: it highlights, a click is OK, and the wheel goes up and down.

## Building
On Linux (x86-64), with [rustup](https://rustup.rs) and CMake:

```bash
tools/setup.sh   # once: gets the webOS SDK and builds SDL, in ~/webos-sdk (or $WEBOS_SDK)
tools/build.sh   # out/tellycine.ipk
```

`cargo test` and `cargo run` work on a PC too, with SDL2 installed (`libsdl2-dev`): the app opens in a window, without the parts that need the TV.

## Layout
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
| `ipk` | `appinfo.json`, icons and splash screen (made from `branding/` by `tools/icons.js`). |
| `tools` | Set-up, building, and installing test builds on a TV (`publish-test-build.sh`, then `deploy.sh` from a computer that reaches it). |

The version is in `Cargo.toml` and `ipk/appinfo.json`; `build.sh` checks they match.

The log is `tellycine.log` beside the program on the TV, started again each time the app opens. The one before is kept as `tellycine.last.log`.
