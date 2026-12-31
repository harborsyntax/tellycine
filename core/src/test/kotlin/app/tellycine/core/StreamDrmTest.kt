package app.tellycine.core

import app.tellycine.core.m3u.StreamDrm
import app.tellycine.core.m3u.StreamDrm.ClearKey
import app.tellycine.core.m3u.StreamDrm.Unsupported
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test
import java.util.Base64

/** Reading how a stream is protected, in each way Kodi's playlists say it. The keys are made up. */
class StreamDrmTest {
    private val id = "000102030405060708090a0b0c0d0e0f"
    private val key = "101112131415161718191a1b1c1d1e1f"
    private val id2 = "202122232425262728292a2b2c2d2e2f"
    private val key2 = "303132333435363738393a3b3c3d3e3f"
    private val one = ClearKey(mapOf(id to key))
    private val two = ClearKey(mapOf(id to key, id2 to key2))

    private fun read(vararg properties: Pair<String, String>) =
        StreamDrm.fromKodi(properties.associate { (name, value) -> "inputstream.adaptive.$name" to value })

    @Test
    fun readsTheJsonProperty() {
        assertEquals(one, read("drm" to """{"org.w3.clearkey":{"license":{"keyids":{"$id":"$key"}}}}"""))
        assertEquals(two, read("drm" to """{"org.w3.clearkey":{"license":{"keyids":{"$id":"$key","$id2":"$key2"}}}}"""))
        // The one that can be unlocked, of several.
        assertEquals(
            one,
            read("drm" to """{"com.widevine.alpha":{"license":{"server_url":"https://example.com/"}},"org.w3.clearkey":{"license":{"keyids":{"$id":"$key"}}}}"""),
        )
        assertEquals(Unsupported("Widevine"), read("drm" to """{"com.widevine.alpha":{"license":{"server_url":"https://example.com/"}}}"""))
        assertNull(read("drm" to """{"none":{"license":{}}}"""))
    }

    @Test
    fun readsTheLegacyProperty() {
        assertEquals(one, read("drm_legacy" to "org.w3.clearkey|$id:$key"))
        assertEquals(two, read("drm_legacy" to "org.w3.clearkey|$id:$key,$id2:$key2"))
        assertEquals(Unsupported("PlayReady"), read("drm_legacy" to "com.microsoft.playready|https://example.com/|a=b"))
        // Keys on a server, or left for the stream to give.
        assertEquals(Unsupported("ClearKey"), read("drm_legacy" to "org.w3.clearkey|https://example.com/keys"))
        assertEquals(Unsupported("ClearKey"), read("drm_legacy" to "org.w3.clearkey"))
    }

    @Test
    fun readsTheOlderPropertiesAndKeysAsJson() {
        val json = """{"keys":[{"kty":"oct","kid":"AAECAwQFBgcICQoLDA0ODw","k":"EBESExQVFhcYGRobHB0eHw"}]}"""
        assertEquals(one, read("license_type" to "org.w3.clearkey", "license_key" to "$id:$key"))
        assertEquals(one, read("license_type" to "clearkey", "license_key" to json))
        assertEquals(one, read("license_type" to "clearkey", "license_key" to """{"$id":"$key"}"""))
        val data = "data:application/json;base64," + Base64.getEncoder().encodeToString(json.toByteArray())
        assertEquals(one, read("drm_legacy" to "org.w3.clearkey|$data"))
        assertEquals(Unsupported("Widevine"), read("license_type" to "com.widevine.alpha", "license_key" to "https://example.com/||R{SSM}|"))
        assertNull(read("license_key" to "$id:$key"))
        assertNull(read("manifest_type" to "mpd"))
    }

    @Test
    fun newerPropertiesComeFirstAndBrokenOnesAreLeft() {
        val legacy = "drm_legacy" to "org.w3.clearkey|$id2:$key2"
        assertEquals(one, read("drm" to """{"org.w3.clearkey":{"license":{"keyids":{"$id":"$key"}}}}""", legacy))
        assertEquals(ClearKey(mapOf(id2 to key2)), read("drm" to """{"org.w3.clear""", legacy))
        for (broken in listOf("", "{", "[]", "null", "1", """{"a":1,"b":null}""".take(1))) assertNull(read("drm" to broken))
        // Only the pairs that are keys.
        assertEquals(one, read("drm_legacy" to "org.w3.clearkey|abc:def,$id:$key,$id2:short"))
        // Upper case, and an id written as a UUID.
        assertEquals(one, read("drm_legacy" to "org.w3.clearkey|00010203-0405-0607-0809-0A0B0C0D0E0F:${key.uppercase()}"))
    }

    @Test
    fun isKeptAsText() {
        for (drm in listOf(one, two, Unsupported("Widevine"))) assertEquals(drm, StreamDrm.decode(drm.encode()))
        assertNull(StreamDrm.decode(null))
        assertNull(StreamDrm.decode(""))
        assertNull(StreamDrm.decode("clearkey|nonsense"))
    }

    @Test
    fun makesALicenceAndKeepsKeysOutOfLogs() {
        assertEquals(
            """{"keys":[{"kty":"oct","kid":"AAECAwQFBgcICQoLDA0ODw","k":"EBESExQVFhcYGRobHB0eHw"}],"type":"temporary"}""",
            one.licence(),
        )
        assertFalse(key in one.toString())
    }
}
