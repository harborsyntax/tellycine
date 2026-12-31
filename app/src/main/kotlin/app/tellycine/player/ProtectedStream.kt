package app.tellycine.player

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.drm.DefaultDrmSessionManager
import androidx.media3.exoplayer.drm.DrmSessionManager
import androidx.media3.exoplayer.drm.DrmSessionManagerProvider
import androidx.media3.exoplayer.drm.FrameworkMediaDrm
import androidx.media3.exoplayer.drm.LocalMediaDrmCallback
import app.tellycine.core.m3u.StreamDrm

/** Unlocks streams with the ClearKey keys their playlist gave, which [PlayerFactory.mediaItem] tags them with. */
@OptIn(UnstableApi::class)
object ClearKeySessions : DrmSessionManagerProvider {
    override fun get(mediaItem: MediaItem): DrmSessionManager {
        val drm = mediaItem.localConfiguration?.tag as? StreamDrm.ClearKey ?: return DrmSessionManager.DRM_UNSUPPORTED
        return DefaultDrmSessionManager.Builder()
            .setUuidAndExoMediaDrmProvider(C.CLEARKEY_UUID, FrameworkMediaDrm.DEFAULT_PROVIDER)
            // Some streams start with a part that isn't scrambled.
            .setPlayClearSamplesWithoutKeys(true)
            .build(LocalMediaDrmCallback(drm.licence().toByteArray()))
    }
}

/**
 * Whether [tracks] have a picture or sound that's protected in a way that can't be unlocked, and
 * nothing else to play. The player reports no error for that: it just shows nothing.
 */
@OptIn(UnstableApi::class)
fun isLocked(tracks: Tracks): Boolean {
    val media = tracks.groups.filter { it.type == C.TRACK_TYPE_VIDEO || it.type == C.TRACK_TYPE_AUDIO }
    fun locked(group: Tracks.Group) = (0 until group.length).all { group.getTrackSupport(it) == C.FORMAT_UNSUPPORTED_DRM }
    // Sound alone isn't worth playing when the picture is locked.
    val video = media.filter { it.type == C.TRACK_TYPE_VIDEO }
    return video.ifEmpty { media }.let { it.isNotEmpty() && it.all(::locked) }
}

/** Whether playback stopped because the stream couldn't be unlocked, so trying again won't help. */
fun isDrmError(e: PlaybackException): Boolean = e.errorCode in 6000..6999

/** Why a protected stream won't play, for people. */
fun lockedMessage(drm: String?): String = when (val known = StreamDrm.decode(drm)) {
    is StreamDrm.ClearKey -> "This channel is protected (DRM), and the key in your playlist didn't unlock it."
    is StreamDrm.Unsupported -> "This channel is protected with ${known.name} (DRM), which Tellycine can't unlock."
    null -> "This stream is protected (DRM), and Tellycine can't unlock it."
}

/** Whether it's unlocked with keys from the playlist, which only the built-in player on this device can use. */
val PlayRequest.hasKeys: Boolean get() = StreamDrm.decode(drm) is StreamDrm.ClearKey
