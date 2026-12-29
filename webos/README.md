# Tellycine for LG webOS

A native Live TV app for rooted LG TVs, in Rust. It's at the start: the current build only tests the TV (window, remote, frame rate). See the [plan](PLAN.md).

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
| `crates/player` | Plays one channel: reads it on one thread and feeds the TV's decoder on another. |
| `crates/stream` | HTTP, MPEG-TS, and reading what the video and sound are. `tests/data` holds short streams made with ffmpeg. |
| `ipk` | `appinfo.json`, icons and splash screen (made from `branding/` by `tools/icons.js`). |
| `tools` | Set-up, building, and installing test builds on a TV (`publish-test-build.sh`, then `deploy.sh` from a computer that reaches it). |

The version is in `Cargo.toml` and `ipk/appinfo.json`; `build.sh` checks they match.

The log is `tellycine.log` beside the program on the TV, started again each time the app opens.
