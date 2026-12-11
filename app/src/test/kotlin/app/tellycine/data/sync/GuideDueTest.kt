package app.tellycine.data.sync

import app.tellycine.data.db.PlaylistEntity
import app.tellycine.data.db.PlaylistType
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** When a TV guide is refreshed automatically: 12 hours after it was last refreshed. */
class GuideDueTest {
    private val now = 1_000 * DAY

    /** A guide refreshed (or found unchanged) [ago], with programmes for most channels for [left] more. */
    private fun guide(ago: Long?, left: Long? = null) = PlaylistEntity(
        name = "Guide", type = PlaylistType.M3U_URL, url = "",
        epgCheckedAt = ago?.let { now - it }, epgCoveredUntil = left?.let { now + it },
    )

    private fun due(ago: Long?, left: Long? = null) = SyncManager.guideDue(guide(ago, left), now)

    @Test
    fun aGuideIsRefreshedEvery12Hours() {
        assertTrue(due(ago = null))
        assertFalse(due(ago = 11 * HOUR))
        assertTrue(due(ago = 12 * HOUR))
        // However much is left: schedules change, and the days to come are added.
        assertTrue(due(ago = 13 * HOUR, left = 6 * DAY))
        // And not sooner, however little: the provider doesn't have more yet.
        assertFalse(due(ago = 6 * HOUR, left = HOUR))
    }

    @Test
    fun guidesImportedBeforeToo() {
        // An older version kept only when it imported the guide.
        val older = PlaylistEntity(name = "Guide", type = PlaylistType.M3U_URL, url = "", epgSyncedAt = now - 13 * HOUR)
        assertTrue(SyncManager.guideDue(older, now))
        assertFalse(SyncManager.guideDue(older.copy(epgSyncedAt = now - 11 * HOUR), now))
    }

    private companion object {
        const val HOUR = 60 * 60 * 1000L
        const val DAY = 24 * HOUR
    }
}
