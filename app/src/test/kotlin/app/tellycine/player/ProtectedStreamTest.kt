package app.tellycine.player

import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.TrackGroup
import androidx.media3.common.Tracks
import androidx.media3.exoplayer.drm.DefaultDrmSessionManager
import androidx.media3.exoplayer.drm.DrmSessionManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tellycine.core.m3u.StreamDrm
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Unlocking protected streams with their playlist's keys, and saying so when they can't be. */
@RunWith(AndroidJUnit4::class)
class ProtectedStreamTest {
    private fun track(mimeType: String, support: Int) = Tracks.Group(
        TrackGroup(Format.Builder().setSampleMimeType(mimeType).build()), false, intArrayOf(support), booleanArrayOf(support == C.FORMAT_HANDLED),
    )

    private fun locked(vararg groups: Tracks.Group) = isLocked(Tracks(groups.toList()))

    @Test
    fun noticesStreamsThatCantBeUnlocked() {
        val video = track(MimeTypes.VIDEO_H264, C.FORMAT_UNSUPPORTED_DRM)
        val sound = track(MimeTypes.AUDIO_AAC, C.FORMAT_UNSUPPORTED_DRM)
        assertTrue(locked(video, sound))
        assertTrue(locked(sound))
        assertTrue(locked(video, track(MimeTypes.AUDIO_AAC, C.FORMAT_HANDLED)))
        assertFalse(locked(track(MimeTypes.VIDEO_H264, C.FORMAT_HANDLED), sound))
        assertFalse(locked(track(MimeTypes.VIDEO_H264, C.FORMAT_HANDLED), track(MimeTypes.AUDIO_AC4, C.FORMAT_UNSUPPORTED_SUBTYPE)))
        // Before the stream's tracks are known.
        assertFalse(isLocked(Tracks.EMPTY))
    }

    @Test
    fun onlyStreamsWithKeysAreUnlocked() {
        val item = MediaItem.Builder().setUri("http://example.com/1.mpd")
        assertSame(DrmSessionManager.DRM_UNSUPPORTED, ClearKeySessions.get(item.build()))
        assertSame(DrmSessionManager.DRM_UNSUPPORTED, ClearKeySessions.get(item.setTag(StreamDrm.Unsupported("Widevine")).build()))
        // Made up.
        val keys = StreamDrm.ClearKey(mapOf("000102030405060708090a0b0c0d0e0f" to "101112131415161718191a1b1c1d1e1f"))
        assertTrue(ClearKeySessions.get(item.setTag(keys).build()) is DefaultDrmSessionManager)
    }

    @Test
    fun saysWhatItsProtectedWith() {
        assertEquals("This channel is protected with Widevine (DRM), which Tellycine can't unlock.", lockedMessage("unsupported|Widevine"))
        assertEquals("This stream is protected (DRM), and Tellycine can't unlock it.", lockedMessage(null))
    }
}
