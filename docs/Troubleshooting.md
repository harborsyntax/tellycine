# Troubleshooting

## Installing
**"App not installed" when updating**
Every release is signed with the same key, so updates install over the top. If Android still refuses, the installed copy was built and signed elsewhere (for example a debug build). Uninstall it once, then install the release.

**Play Protect warns about an unknown developer**
This is normal for apps installed outside the Play Store. Tap **More details → Install anyway**.

## Playlists
**Login failed**
For Xtream Codes, check the server address (including `http://` and the port), the username and the password. For Dispatcharr, use the user's *Xtream* password, not the web login.

**HTTP 401 / 403 while loading**
Your credentials are wrong, or the provider requires a particular user agent. Pick one under **Edit → Advanced options → User agent**. Try the app your provider recommends (TiviMate and IPTV Smarters Pro are common), or enter a custom one.

**"That isn't a playlist" / "The server didn't send a list of channels" / "There are no live channels in it"**
What your provider sent had no channels in it, so Tellycine kept the ones it had.
- **"That isn't a playlist":** the provider sent something else, often a web page asking you to sign in, or nothing at all. Open the link in a browser to see what it gives. The link may have changed or your subscription run out.
- **"The server didn't send a list of channels"** (Xtream Codes): your login was accepted, but the server sent something else, such as an error. It may be busy or being worked on, so try **Refresh** again later.
- **"There are no live channels in it"** (or "no live channels, movies or series"): the playlist is empty, or has only movies and series while **Movies & series** is off (see [Adding playlists](Adding-Playlists.md#movies--series)).

**"TV guide: It couldn't be read" / "There are no programmes in it" / "There isn't enough memory to unpack it"**
The playlist's guide couldn't be used, so Tellycine kept the one it had. It tries again at the next refresh.
- **"There are no programmes in it":** the guide is empty, or the provider sent something else, often a web page asking you to sign in. Open the guide's link in a browser to see what it gives.
- **"It couldn't be read":** the file is damaged or was cut short. If it goes on, tell your provider.
- **"There isn't enough memory to unpack it":** the guide is compressed with XZ in a way that takes more memory than your device can give it. If your provider has a `.xml.gz` version, use that.

**No TV guide, or the wrong guide**
- **Check the guide URL:** make sure the playlist has one. Look under **Edit → Advanced options**, or for `url-tvg` in the M3U file.
- **Check the channel IDs:** channels match the guide by `tvg-id`, then by name. If your playlist's IDs don't match the guide's channel IDs, add the matching guide URL. To keep the playlist's own guide as well, tick **Also use the provider's guide** (see [Adding playlists](Adding-Playlists.md#advanced-options)).
- **Try a manual refresh:** use **⋮ → Update TV guide only**.

**A channel shows another region's schedule**
Channels without a `tvg-id` are matched to the guide by name, and Tellycine uses the first guide channel with that name. If that's the wrong region, give the channel the right `tvg-id` in your playlist.

## Playback
**A channel won't play**
- **Try again:** many IPTV streams drop now and then. Tap **Try again**.
- **Try HLS:** turn on **Settings → Prefer HLS for Xtream live TV**, then refresh the playlist.
- **Try another app:** **Open with…** an external player to see whether the stream works there.

**"This device can't decode the stream"**
The stream uses a codec your phone doesn't support. Try an external player such as VLC.

**"This channel is protected…"**
The channel has DRM that Tellycine can't unlock, or your playlist has the key for a different stream: refresh the playlist and try again. See [Player](Player.md#protected-channels).

**A protected channel's picture is black or scrambled, with no message**
The key in your playlist is probably wrong or out of date. Android doesn't report that, so Tellycine can't tell you. Refresh the playlist, or ask whoever provides it.

**No sound on some channels**
- **"No sound: it's in …":** the channel's sound is in a format neither your device nor Tellycine can play, such as Dolby AC-4. Tap **Open with…** on the message to try another app. See [Player](Player.md#sound).
- **No message:** check the volume, and that the channel isn't muted in multi-view. If the channel has more than one soundtrack, try another with the player's **settings** button (on a TV, **audio & subtitles**).
- **On a TV with a soundbar or receiver:** Dolby goes straight to them. If they don't support it, try turning off surround sound (or setting it to stereo or PCM) in the TV box's sound settings.

## Casting
**Cast button missing**
Your phone needs Google Play services, and a Cast device must be on the same Wi-Fi.

**Casting fails**
See [what can't be cast](Chromecast.md#what-cant-be-cast). Raw MPEG-TS streams, including Dispatcharr live channels, and streams that need special headers usually won't play on a Chromecast.

## Dispatcharr
**"Your Dispatcharr user doesn't have permission"**
Ask your Dispatcharr admin to give your user DVR access: *view* or *manage*. Sharing source URLs also needs a *Standard* user or above.

## Downloads
**A download says "Waiting for Wi-Fi"**
**Download over Wi-Fi only** is on. Connect to Wi-Fi, or turn the setting off in Settings and start the download again.

**"This title is a live-style stream (HLS or DASH) and can't be downloaded"**
Your provider only offers this title as a stream of short segments, which can't be saved as one file.

**A download failed with "The server returned HTTP 4xx"**
The provider refused the download. Check you can stream the title, and that you aren't already at your provider's connection limit (for example, watching live TV at the same time). Then tap retry.

## Android TV
**Tellycine isn't in the TV's app list**
It's listed with a wide banner. On Google TV, look under **Apps → See all**. If you installed it with Downloader and still can't find it, open it from **Settings → Apps**.

**"Choose file" doesn't open anything**
Many TVs don't have a file picker. Use **Add from phone** on the Playlists screen to send the playlist file from your phone, or use a playlist URL.

**Add from phone: the page won't open on my phone**
Check the phone is on the same Wi-Fi network as the TV (not mobile data or a guest network), and that the Add from phone screen is still open on the TV. Some routers keep devices apart ("client isolation"); turn that off, or use the on-screen form instead.

**Long-pressing does nothing**
Hold **OK** for about half a second, then let go: the options open when you release. **Menu**, if your remote has one, opens a channel's options too.

**The picture judders on 25 or 50 fps channels**
Turn on **Settings → Match the TV's refresh rate**, or Google TV's **Match content frame rate**. Not every stream says its frame rate, so it doesn't always apply.

**My Fire TV won't install it**
Newer Fire TV devices run Amazon's Vega OS, which can't run Android apps. Fire TV devices with Fire OS can install it with Downloader.

## Reporting a problem
If Tellycine closed unexpectedly, **Settings → Problems → Last problem** says what went wrong and where: the error it couldn't handle, or (from Android 11) that Android closed it while it was on screen, to free memory or because it stopped responding. On a TV, scan its QR code with your phone's camera to copy it, or photograph the report shown below it; on a phone, share it. It says which version and device, and where in Tellycine, without links, addresses or server names, and it stays on your device unless you pass it on. **Forget it** clears it.

Open an issue on GitHub with it and what you were doing at the time, or include the output of `adb logcat` captured while the problem happens.
