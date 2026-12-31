package app.tellycine.core

import app.tellycine.core.m3u.M3uEntry
import app.tellycine.core.m3u.M3uParser
import app.tellycine.core.m3u.StreamDrm
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class M3uParserTest {

    private fun parse(text: String): Pair<List<String>, List<M3uEntry>> {
        val entries = ArrayList<M3uEntry>()
        var epg = emptyList<String>()
        M3uParser().parse(text.reader().buffered(), onHeader = { epg = it.epgUrls }) { entries += it }
        return epg to entries
    }

    @Test
    fun parsesExtendedAttributesAndHeader() {
        val (epg, entries) = parse(
            """
            ﻿#EXTM3U url-tvg="http://epg.example/a.xml.gz,http://epg.example/b.xml" x-tvg-url="http://epg.example/a.xml.gz"
            #EXTINF:-1 tvg-id="bbc1.uk" catchup="default" catchup-source="?utc={utc}" catchup-days="5" tvg-name="BBC One" tvg-logo="http://logo/bbc1.png" group-title="UK, General",BBC One HD
            http://host/live/u/p/1.ts

            #EXTINF:0,Plain Channel
            #EXTGRP:Misc
            #EXTVLCOPT:http-user-agent=Kodi/20
            http://host/plain.m3u8
            #EXTINF:-1 tvg-id="" group-title="Movies",The Movie (2020)
            http://host/movie/u/p/55.mkv|User-Agent=VLC&Referer=http://ref
            """.trimIndent()
        )
        assertEquals(listOf("http://epg.example/a.xml.gz", "http://epg.example/b.xml"), epg)
        assertEquals(3, entries.size)

        val bbc = entries[0]
        assertEquals("BBC One HD", bbc.name)
        assertEquals("bbc1.uk", bbc.tvgId)
        assertEquals("BBC One", bbc.tvgName)
        assertEquals("http://logo/bbc1.png", bbc.logo)
        assertEquals("UK, General", bbc.group)
        assertEquals(ContentKind.LIVE, ContentKind.classify(bbc.url))
        assertEquals("default", bbc.catchupType)
        assertEquals("?utc={utc}", bbc.catchupSource)
        assertEquals(5, bbc.catchupDays)

        val plain = entries[1]
        assertEquals("Plain Channel", plain.name)
        assertEquals("Misc", plain.group)
        assertEquals("Kodi/20", plain.userAgent)

        val movie = entries[2]
        assertNull(movie.tvgId)
        assertEquals("http://host/movie/u/p/55.mkv", movie.url)
        assertEquals("VLC", movie.userAgent)
        assertEquals("http://ref", movie.referrer)
        assertEquals(ContentKind.MOVIE, ContentKind.classify(movie.url))
    }

    @Test
    fun readsProtectionAndHeadersForTheirEntryOnly() {
        val (_, entries) = parse(
            """
            #EXTM3U
            #EXTINF:-1,Protected
            #EXTVLCOPT:http-user-agent="Some Browser/1.0 (X11; Linux)"
            #EXTVLCOPT:http-origin=https://example.com
            #EXTVLCOPT:http-referrer="https://example.com/"
            #KODIPROP:inputstream.adaptive.drm_legacy=org.w3.clearkey|$ID:$KEY
            http://host/one.mpd
            #EXTINF:-1,Plain
            #KODIPROP:inputstream.adaptive.manifest_type=mpd
            http://host/two.mpd|Origin=https://two.example
            """.trimIndent()
        )
        assertEquals("Some Browser/1.0 (X11; Linux)", entries[0].userAgent)
        assertEquals("https://example.com", entries[0].origin)
        assertEquals("https://example.com/", entries[0].referrer)
        assertEquals(StreamDrm.ClearKey(mapOf(ID to KEY)), entries[0].drm)
        assertEquals("http://host/two.mpd", entries[1].url)
        assertEquals("https://two.example", entries[1].origin)
        assertNull(entries[1].userAgent)
        assertNull(entries[1].drm)
    }

    @Test
    fun handlesBareUrlsAndCrlf() {
        val (_, entries) = parse("#EXTM3U\r\nhttp://a/b/c.mp4\r\n#EXTINF:-1,Name, with comma\r\nhttp://x/y\r\n")
        assertEquals(2, entries.size)
        assertEquals("c.mp4", entries[0].name)
        assertEquals(ContentKind.MOVIE, ContentKind.classify(entries[0].url))
        assertEquals("Name, with comma", entries[1].name)
    }

    @Test
    fun onlyAddressesAreEntries() {
        // A login page sent instead of the playlist, with status 200.
        val page = """
            <!DOCTYPE html>
            <html>
            <head><title>Sign in</title>
            <link rel="stylesheet" href="https://example.com/style.css"></head>
            <body>
            Your session has expired | sign in again
            <a href="https://example.com/login">https://example.com/login</a>
            </body>
            </html>
        """.trimIndent()
        assertEquals(emptyList<M3uEntry>(), parse(page).second)

        // A picture, or a channel's own video: every byte there is, with lines among them.
        val binary = ByteArray(64 * 1024) { (it * 31 + it / 256).toByte() }
        var count = 0
        assertEquals(0, M3uParser().parse(binary.inputStream().bufferedReader()) { count++ })
        assertEquals(0, count)

        // Nothing says what a relative address is relative to. The name before it isn't the next one's.
        val (_, entries) = parse(
            """
            #EXTM3U
            #EXTINF:-1 group-title="News",Relative
            channels/one.ts
            /storage/emulated/0/Movies/two.mp4
            ://nothing
            http://host/three.ts
            #EXTINF:-1,Four
            rtp://@239.0.0.1:5000
            #EXTINF:-1,Five
            RTSP://host/five
            """.trimIndent()
        )
        assertEquals(
            listOf("three.ts" to "http://host/three.ts", "Four" to "rtp://@239.0.0.1:5000", "Five" to "RTSP://host/five"),
            entries.map { it.name to it.url },
        )
        assertNull(entries[0].group)
    }

    @Test
    fun classifiesSeries() {
        assertEquals(ContentKind.SERIES, ContentKind.classify("http://h:80/series/u/p/123.mkv"))
        assertEquals(ContentKind.LIVE, ContentKind.classify("http://h:80/u/p/123"))
    }

    @Test
    fun theGooglePlayReviewPlaylistParses() {
        // The playlist given to Play reviewers (play/review-playlist.m3u), with its comment lines.
        val (_, entries) = parse(java.io.File("../play/review-playlist.m3u").readText())
        assertEquals(
            listOf("Akamai live test stream", "Apple HLS test pattern", "Big Buck Bunny", "Tears of Steel"),
            entries.map { it.name },
        )
        assertEquals(true, entries.all { it.url.startsWith("https://") })
    }

    private companion object {
        // Made up.
        const val ID = "000102030405060708090a0b0c0d0e0f"
        const val KEY = "101112131415161718191a1b1c1d1e1f"
    }
}
