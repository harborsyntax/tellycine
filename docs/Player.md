# Player

Tellycine's built-in player uses Android's Media3 (ExoPlayer). It plays HLS, MPEG-TS, DASH and ordinary video files.

## On phones and tablets
- **Upright:** the video plays at the top of the app, and you can keep browsing below it: switch tabs, look through the guide or pick another channel. Tap the video for its controls, including channel up and down and **✕** to stop playing.
- **Full screen:** turn the device sideways, or press the **full screen** button in the bottom corner. To go back, press the button again, press **Back** or turn the device upright. Turning the device needs auto-rotate on; the button works either way.
- **Picture-in-picture:** go to your home screen or another app while a video is playing and it carries on in a small window. Tap the window and its expand button to come back, or close it to stop playing. Paused videos, and videos playing on a Chromecast, don't open a window.

On a TV, the player always fills the screen. See [Android TV](Android-TV.md).

## Controls
Tap the video to show the controls.

**Standard playback controls:**
- play/pause and seeking; on movies, episodes and replays, also 10 s back and 30 s forward
- the **settings** button, for audio and subtitle tracks and playback speed

**Top bar** (full screen):
- **← Back**
- **Channel up / down** and the **channel list**, on live TV. Switching stays within the category you opened the channel from.
- **Cast**, when a Chromecast is on your network. See [Chromecast](Chromecast.md).
- **Resize:** cycles through **Fit**, **Zoom** and **Stretch**.
- **Stats for nerds:** shows what the player knows about the stream, updated every second: the stream type, video and audio formats, HDR and colour information, the decoders used, download rate, buffer, dropped frames and the screen's resolution and refresh rate. Press it again to hide them.
- **Picture-in-picture:** puts the video in a small window straight away.

Movies and episodes save your position as you watch, so you can resume later. Live streams that drop are retried automatically a few times.

## Sound
Many channels and movies have Dolby Digital (AC-3), Dolby Digital Plus (E-AC-3), DTS, Dolby TrueHD or MPEG audio (MP2, common on broadcast channels) sound, which not every phone or TV box can play. Tellycine plays these itself, with [FFmpeg](https://ffmpeg.org), when the device can't. Where it can, the device's own decoder is used, and Dolby is passed to your TV or receiver as before.

A few formats, such as Dolby AC-4 and MPEG-H, Tellycine can't play either. On those channels you get the picture without sound, and the player says which format the sound is in. Use **Open with…** to try another app, such as VLC: on phones, it's on the message; on a TV, it's in the controls.

## Protected channels
Some live channels are protected (DRM). Tellycine plays ones protected with **ClearKey**, for streams you have the right to watch, when your M3U playlist gives their keys the way Kodi's playlists do: `#KODIPROP:inputstream.adaptive.drm`, `drm_legacy`, or the older `license_type` and `license_key`. If you had the playlist before updating Tellycine to a version that supports this, refresh it first.

- They only play in the built-in player on your device: not on a Chromecast or in another app.
- Widevine, PlayReady and ClearKey keys from a licence server aren't supported, and nor are protected movies, series and catch-up. The player says so when a stream is protected and it can't unlock it.

## External players
- **One stream:** long-press a channel and choose **Open with…**, then pick any installed video app.
- **Everything:** set **Settings → Default player → External app**. Android then asks which app to use, and you can choose one to always use.

Tellycine passes the title, user agent, referrer and origin to apps that support them, such as VLC and MX Player. Dispatcharr recordings always play in the built-in player, because they need a login header other apps can't send.
