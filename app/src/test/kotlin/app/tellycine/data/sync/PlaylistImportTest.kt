package app.tellycine.data.sync

import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tellycine.TellycineApp
import app.tellycine.core.m3u.StreamDrm
import app.tellycine.data.db.PlaylistEntity
import app.tellycine.data.db.PlaylistType
import app.tellycine.data.db.SyncState
import app.tellycine.player.PlayRequest
import app.tellycine.player.PlayerFactory
import app.tellycine.testing.FakeHttpServer
import app.tellycine.ui.live.liveRequest
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

/** Refreshing an M3U playlist: what comes back replaces what was there only if it's a playlist. */
@RunWith(AndroidJUnit4::class)
class PlaylistImportTest {
    private val app = ApplicationProvider.getApplicationContext<TellycineApp>()
    private val db = app.container.database
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val manager = SyncManager(db, PlaylistSyncer(app, db, app.container.downloader), app.container.settings, scope)

    /** What the server answers, whatever it's asked for. */
    private var answer = ""
    private val server = FakeHttpServer { _, _ -> answer }

    @After
    fun tearDown() {
        scope.cancel()
        server.close()
    }

    private fun playlist(vodEnabled: Boolean = true): Long = runBlocking(Dispatchers.IO) {
        db.playlists().insert(
            PlaylistEntity(name = "Mine", type = PlaylistType.M3U_URL, url = "${server.url}/list.m3u", vodEnabled = vodEnabled)
        )
    }

    private fun stored(pid: Long) = runBlocking(Dispatchers.IO) { db.playlists().get(pid)!! }

    /** Refreshes it with the server answering [with], and returns the playlist as the screens then show it. */
    private fun refresh(pid: Long, with: String): PlaylistEntity {
        answer = with
        manager.sync(pid)
        val until = System.currentTimeMillis() + 30_000
        while (manager.isSyncing(pid) && System.currentTimeMillis() < until) Thread.sleep(20)
        return stored(pid)
    }

    /** The playlist's titles, categories and episodes. */
    private fun content(pid: Long): List<String> = listOf(
        "SELECT kind || ' ' || name FROM streams WHERE playlistId = ? ORDER BY kind, sortOrder",
        "SELECT kind || ' in ' || name || ': ' || itemCount FROM categories WHERE playlistId = ? ORDER BY kind, sortOrder",
        "SELECT title FROM episodes WHERE playlistId = ? ORDER BY title",
    ).flatMap { sql ->
        db.openHelper.readableDatabase.query(sql, arrayOf<Any>(pid))
            .use { c -> generateSequence { if (c.moveToNext()) c.getString(0) else null }.toList() }
    }

    @Test
    fun anAnswerThatIsntAPlaylistKeepsTheOldChannels() {
        val pid = playlist()
        val before = refresh(pid, LIST)
        assertEquals(SyncState.IDLE, before.syncState)
        val content = listOf(
            "LIVE One", "LIVE Two", "MOVIE A Film", "SERIES A Show",
            "LIVE in News: 2", "MOVIE in Films: 1", "SERIES in Shows: 1", "A Show S01E01",
        )
        assertEquals(content, content(pid))

        val page = "<!DOCTYPE html>\n<html>\n<body>\n<p>Please sign in at https://example.com/</p>\n</body>\n</html>\n"
        for ((answer, message) in listOf(
            page to "That isn't a playlist",
            "" to "That isn't a playlist",
            // As a subscription that has run out can answer.
            "#EXTM3U\n" to "There are no live channels in it",
        )) {
            val after = refresh(pid, answer)
            assertEquals(content, content(pid))
            // It says why, and otherwise it's as it was.
            assertEquals(before.copy(syncState = SyncState.ERROR, syncMessage = message), after)
        }

        // A playlist again: it's replaced, and there's nothing wrong any more.
        val after = refresh(pid, "#EXTM3U\n#EXTINF:-1 group-title=\"News\",Three\nhttp://example.com/3.ts\n")
        assertEquals(listOf("LIVE Three", "LIVE in News: 1"), content(pid))
        assertEquals(SyncState.IDLE, after.syncState)
        assertNull(after.syncMessage)
    }

    @Test
    fun onlyFilmsWithFilmsOffKeepsTheOldChannels() {
        val pid = playlist(vodEnabled = false)
        refresh(pid, LIST)
        val content = listOf("LIVE One", "LIVE Two", "LIVE in News: 2")
        assertEquals(content, content(pid))

        val films = "#EXTINF:-1 group-title=\"Films\",A Film\nhttp://example.com/movie/film.mkv\n"
        val after = refresh(pid, films)
        assertEquals(content, content(pid))
        assertEquals(SyncState.ERROR, after.syncState)
        assertEquals("There are no live channels in it", after.syncMessage)

        // With films on, they're all it needs.
        val withFilms = playlist()
        assertEquals(SyncState.IDLE, refresh(withFilms, films).syncState)
        assertEquals(listOf("MOVIE A Film", "MOVIE in Films: 1"), content(withFilms))
    }

    @Test
    fun channelsKeepTheirKeysAndHeadersAllTheWayToThePlayer() {
        // Made up.
        val keys = "000102030405060708090a0b0c0d0e0f:101112131415161718191a1b1c1d1e1f"
        val pid = playlist()
        refresh(
            pid,
            "#EXTM3U\n#EXTINF:-1,Locked\n#EXTVLCOPT:http-origin=https://example.com\n" +
                "#KODIPROP:inputstream.adaptive.drm_legacy=org.w3.clearkey|$keys\nhttp://example.com/1.mpd\n" +
                "#EXTINF:-1,Plain\nhttp://example.com/2.mpd\n",
        )
        val (locked, plain) = runBlocking(Dispatchers.IO) { app.container.content.channelList(pid, null) }.map { liveRequest(null, it) }
        assertEquals("https://example.com", locked.origin)
        assertEquals("clearkey|$keys", locked.drm)
        assertNull(plain.origin)
        assertNull(plain.drm)

        // And through the intent that opens a TV's player.
        assertEquals(locked, PlayRequest.fromIntent(locked.toIntent(app)))
        val factory = PlayerFactory(app, app.container.httpClient)
        assertEquals(StreamDrm.decode(locked.drm), factory.mediaItem(locked).localConfiguration?.tag)
        assertNull(factory.mediaItem(plain).localConfiguration?.tag)
    }

    private companion object {
        const val LIST = "#EXTM3U\n" +
            "#EXTINF:-1 group-title=\"News\",One\nhttp://example.com/1.ts\n" +
            "#EXTINF:-1 group-title=\"News\",Two\nhttp://example.com/2.ts\n" +
            "#EXTINF:-1 group-title=\"Films\",A Film\nhttp://example.com/movie/film.mkv\n" +
            "#EXTINF:-1 group-title=\"Shows\",A Show S01E01\nhttp://example.com/series/show1.mkv\n"
    }
}
