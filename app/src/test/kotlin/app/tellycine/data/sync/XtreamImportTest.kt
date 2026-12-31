package app.tellycine.data.sync

import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tellycine.TellycineApp
import app.tellycine.core.ContentKind
import app.tellycine.data.db.PlaylistEntity
import app.tellycine.data.db.PlaylistType
import app.tellycine.data.db.SyncState
import app.tellycine.testing.FakeHttpServer
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

/** Refreshing an Xtream Codes playlist: each kind's list replaces what was there only if it's a list. */
@RunWith(AndroidJUnit4::class)
class XtreamImportTest {
    private val app = ApplicationProvider.getApplicationContext<TellycineApp>()
    private val db = app.container.database
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val manager = SyncManager(db, PlaylistSyncer(app, db, app.container.downloader), app.container.settings, scope)

    /** What the server answers for each action, or null for "500 Error". */
    private val answers = HashMap<String, String?>()
    private val server = FakeHttpServer { path, query ->
        when (path) {
            "/xmltv.php" -> GUIDE
            else -> {
                val action = query.substringAfter("&action=", "")
                if (action.isEmpty()) """{"user_info":{"auth":1},"server_info":{}}""" else answers[action] ?: throw FakeHttpServer.Status(500)
            }
        }
    }

    init {
        everything()
    }

    @After
    fun tearDown() {
        scope.cancel()
        server.close()
    }

    private fun everything() {
        answers["get_live_categories"] = """[{"category_id":"1","category_name":"News"}]"""
        answers["get_live_streams"] = """[{"stream_id":1,"name":"One","category_id":"1"},{"stream_id":2,"name":"Two","category_id":"1"}]"""
        answers["get_vod_categories"] = """[{"category_id":"5","category_name":"Films"}]"""
        answers["get_vod_streams"] = """[{"stream_id":7,"name":"A Film","category_id":"5"}]"""
        answers["get_series_categories"] = """[{"category_id":"6","category_name":"Shows"}]"""
        answers["get_series"] = """[{"series_id":8,"name":"A Show","category_id":"6"}]"""
    }

    private fun playlist(): Long = runBlocking(Dispatchers.IO) {
        db.playlists().insert(PlaylistEntity(name = "Mine", type = PlaylistType.XTREAM, url = server.url, username = "u", password = "p"))
    }

    private fun stored(pid: Long) = runBlocking(Dispatchers.IO) { db.playlists().get(pid)!! }

    private fun change(pid: Long, change: (PlaylistEntity) -> PlaylistEntity) =
        runBlocking(Dispatchers.IO) { db.playlists().upsert(change(db.playlists().get(pid)!!)) }

    /** Refreshes it, and returns the playlist as the screens then show it. */
    private fun refresh(pid: Long): PlaylistEntity {
        manager.sync(pid)
        val until = System.currentTimeMillis() + 30_000
        while (manager.isSyncing(pid) && System.currentTimeMillis() < until) Thread.sleep(20)
        return stored(pid)
    }

    /** The playlist's titles, each with its category's name. */
    private fun content(pid: Long): List<String> = db.openHelper.readableDatabase.query(
        """SELECT s.kind || ' ' || s.name || ' in ' || COALESCE(c.name, 'none') FROM streams s LEFT JOIN categories c
             ON c.playlistId = s.playlistId AND c.kind = s.kind AND c.categoryId = s.categoryId
           WHERE s.playlistId = ? ORDER BY s.kind, s.sortOrder""",
        arrayOf<Any>(pid),
    ).use { c -> generateSequence { if (c.moveToNext()) c.getString(0) else null }.toList() }

    private fun counts(p: PlaylistEntity) = listOf(p.liveCount, p.movieCount, p.seriesCount)

    private val live = listOf("LIVE One in News", "LIVE Two in News")
    private val movies = listOf("MOVIE A Film in Films")
    private val series = listOf("SERIES A Show in Shows")

    @Test
    fun channelsThatArentAListKeepEverything() {
        val pid = playlist()
        val before = refresh(pid)
        assertEquals(SyncState.IDLE, before.syncState)
        assertEquals(live + movies + series, content(pid))
        assertEquals(listOf(2, 1, 1), counts(before))

        // These would replace the old ones, if the channels could be read.
        answers["get_vod_streams"] = """[{"stream_id":9,"name":"Another Film"}]"""
        for (answer in listOf(PAGE, "", """{"user_info":{"auth":0}}""", """[{"error":"Too many requests"}]""")) {
            answers["get_live_streams"] = answer
            val after = refresh(pid)
            assertEquals(live + movies + series, content(pid))
            assertEquals(before.copy(syncState = SyncState.ERROR, syncMessage = "The server didn't send a list of channels"), after)
        }

        everything()
        assertEquals(before.copy(lastSyncedAt = null), refresh(pid).copy(lastSyncedAt = null, epgCheckedAt = before.epgCheckedAt))
    }

    @Test
    fun moviesAndSeriesThatCouldntBeLoadedStay() {
        val pid = playlist()
        refresh(pid)
        runBlocking(Dispatchers.IO) { db.tmdb().setTmdb(pid, ContentKind.MOVIE, "7", 42, 7.9, "/p.jpg", null) }
        fun film() = runBlocking(Dispatchers.IO) { db.content().getStream(pid, ContentKind.MOVIE, "7") }!!
        val before = film()

        // The channels are replaced meanwhile, and so are the series when only the movies failed.
        answers["get_live_streams"] = """[{"stream_id":3,"name":"Three","category_id":"1"}]"""
        answers["get_series"] = """[{"series_id":8,"name":"A Show","category_id":"6"},{"series_id":9,"name":"New Show","category_id":"6"}]"""
        for (answer in listOf(null, PAGE, "", """{"user_info":{"auth":0}}""")) {
            answers["get_vod_streams"] = answer
            val after = refresh(pid)
            assertEquals(SyncState.IDLE, after.syncState)
            assertEquals(listOf("LIVE Three in News") + movies + series + "SERIES New Show in Shows", content(pid))
            assertEquals(listOf(1, 1, 2), counts(after))
        }
        // As they were, with when they were first seen and what TMDB said.
        assertEquals(before, film())

        answers["get_series"] = null
        assertEquals(listOf(1, 1, 2), counts(refresh(pid)))
        assertEquals(listOf("LIVE Three in News") + movies + series + "SERIES New Show in Shows", content(pid))
    }

    @Test
    fun categoriesThatCouldntBeLoadedKeepTheirNames() {
        val pid = playlist()
        refresh(pid)
        answers["get_live_categories"] = PAGE
        answers["get_vod_categories"] = null
        answers["get_vod_streams"] = """[{"stream_id":7,"name":"A Film","category_id":"5"},{"stream_id":9,"name":"Another","category_id":"99"}]"""
        assertEquals(SyncState.IDLE, refresh(pid).syncState)
        assertEquals(live + movies + "MOVIE Another in none" + series, content(pid))

        // With no names from before, the titles come without.
        val new = playlist()
        assertEquals(SyncState.IDLE, refresh(new).syncState)
        assertEquals(
            listOf("LIVE One in none", "LIVE Two in none", "MOVIE A Film in none", "MOVIE Another in none") + series,
            content(new),
        )
    }

    @Test
    fun anEmptyListIsStillAList() {
        val pid = playlist()
        refresh(pid)
        // The provider has stopped offering series. (Some say so with null or false.)
        for (nothing in listOf("[]", "{}", "null", "false")) {
            everything()
            refresh(pid)
            answers["get_series"] = nothing
            assertEquals(listOf(2, 1, 0), counts(refresh(pid)))
            assertEquals(live + movies, content(pid))
        }
        // An account with only movies.
        answers["get_live_streams"] = "[]"
        val after = refresh(pid)
        assertEquals(SyncState.IDLE, after.syncState)
        assertEquals(movies, content(pid))
        assertEquals(listOf(0, 1, 0), counts(after))
    }

    @Test
    fun nothingInAnyListKeepsEverything() {
        val pid = playlist()
        val before = refresh(pid)
        for (action in listOf("get_live_streams", "get_vod_streams", "get_series")) answers[action] = "[]"
        assertEquals(
            before.copy(syncState = SyncState.ERROR, syncMessage = "There are no live channels, movies or series in it"),
            refresh(pid),
        )
        // An account with only movies, which couldn't be loaded: not one with nothing.
        answers["get_vod_streams"] = null
        assertEquals("The server didn't send a list of movies", refresh(pid).syncMessage)
        assertEquals(live + movies + series, content(pid))

        // With movies and series off, only channels count.
        change(pid) { it.copy(vodEnabled = false) }
        assertEquals("There are no live channels in it", refresh(pid).syncMessage)
        assertEquals(live + movies + series, content(pid))
    }

    @Test
    fun onlyWhatsStillTheAccountsStays() {
        val pid = playlist()
        refresh(pid)
        // Switched off, movies and series go.
        change(pid) { it.copy(vodEnabled = false) }
        assertEquals(listOf(2, 0, 0), counts(refresh(pid)))
        assertEquals(live, content(pid))

        change(pid) { it.copy(vodEnabled = true) }
        refresh(pid)
        assertEquals(live + movies + series, content(pid))
        // So do another login's: their addresses have the old one in them.
        change(pid) { it.copy(username = "other") }
        answers["get_vod_streams"] = null
        assertEquals(listOf(2, 0, 1), counts(refresh(pid)))
        assertEquals(live + series, content(pid))
    }

    private companion object {
        const val PAGE = "<!DOCTYPE html>\n<html>\n<body>\nPlease try again later\n</body>\n</html>\n"

        val GUIDE: String = SimpleDateFormat("yyyyMMddHHmmss Z", Locale.US).apply { timeZone = TimeZone.getTimeZone("UTC") }.let { time ->
            val now = System.currentTimeMillis()
            "<tv><programme start=\"${time.format(Date(now))}\" stop=\"${time.format(Date(now + 3_600_000))}\" channel=\"one\"><title>News</title></programme></tv>"
        }
    }
}
