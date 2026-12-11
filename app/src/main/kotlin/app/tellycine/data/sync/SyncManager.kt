package app.tellycine.data.sync

import android.util.Log
import app.tellycine.data.db.PlaylistEntity
import app.tellycine.data.db.SyncState
import app.tellycine.data.db.TellycineDatabase
import app.tellycine.data.settings.SettingsRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import java.util.concurrent.ConcurrentHashMap

data class SyncProgress(val message: String, val fraction: Float?)

/**
 * Runs playlist refreshes in the application scope, one at a time, and exposes live
 * progress for the UI. [onContentSynced] runs after each playlist's content is refreshed, and
 * [onRefreshed] after its content or guide changed, with its id and whether its content did.
 */
class SyncManager(
    private val db: TellycineDatabase,
    private val syncer: PlaylistSyncer,
    private val settings: SettingsRepository,
    private val scope: CoroutineScope,
    private val onContentSynced: () -> Unit = {},
    private val onRefreshed: (playlistId: Long, contentChanged: Boolean) -> Unit = { _, _ -> },
) {
    private val dao = db.playlists()
    private val jobs = ConcurrentHashMap<Long, Job>()
    private val permits = Semaphore(1)

    private val _progress = MutableStateFlow<Map<Long, SyncProgress>>(emptyMap())
    val progress: StateFlow<Map<Long, SyncProgress>> = _progress.asStateFlow()

    fun isSyncing(playlistId: Long) = jobs[playlistId]?.isActive == true

    /** Refreshes the playlist's content and/or TV guide. No-op if already running. */
    fun sync(playlistId: Long, content: Boolean = true, epg: Boolean = true) {
        if (isSyncing(playlistId)) return
        val job = scope.launch {
            setProgress(playlistId, SyncProgress("Waiting…", null))
            dao.setSyncState(playlistId, SyncState.SYNCING, null)
            try {
                permits.withPermit { run(playlistId, content, epg) }
            } catch (e: CancellationException) {
                dao.setSyncState(playlistId, SyncState.IDLE, null)
                throw e
            } catch (e: Exception) {
                Log.w(TAG, "Sync failed for $playlistId", e)
                dao.setSyncState(playlistId, SyncState.ERROR, e.message ?: e.javaClass.simpleName)
            } finally {
                _progress.update { it - playlistId }
                jobs.remove(playlistId)
            }
        }
        jobs[playlistId] = job
    }

    fun cancel(playlistId: Long) {
        jobs[playlistId]?.cancel()
    }

    /** Refreshes that were running when the app last stopped aren't any more: as the app starts. */
    private var started: Job? = null

    fun start() {
        started = scope.launch { dao.resetInterruptedSyncs() }
    }

    private var checking: Job? = null

    /**
     * While the app is on screen ([shown]), refreshes what's due ([refreshDue]): a little after
     * it opens or comes back, so its first screen isn't competing with a download, and every hour
     * while it stays open. Android keeps the app running in the background for days on a TV, so
     * this, and not the app starting, is when it opens.
     */
    fun setShown(shown: Boolean) {
        checking?.cancel()
        checking = if (!shown) null else scope.launch {
            started?.join()
            delay(LAUNCH_DELAY)
            while (true) {
                try {
                    refreshDue()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.w(TAG, "Couldn't tell what's due to refresh", e)
                }
                delay(CHECK_EVERY)
            }
        }
    }

    /**
     * Refreshes playlists whose content is older than a day, and guides last refreshed 12 hours
     * ago or more ([guideDue]), unless automatic refreshes are off: the playlist in use first.
     * (They run one at a time.)
     */
    suspend fun refreshDue() {
        val prefs = settings.current()
        if (!prefs.refreshOnLaunch) return
        val playlists = dao.getAll().sortedByDescending { it.id == prefs.activePlaylistId }
        for (p in playlists) {
            val (content, guide) = due(p) ?: continue
            sync(p.id, content = content, epg = guide)
        }
    }

    /** What of [p] needs refreshing, its content and its guide, or null if neither does. */
    private fun due(p: PlaylistEntity): Pair<Boolean, Boolean>? {
        val now = System.currentTimeMillis()
        val content = p.lastSyncedAt == null || now - p.lastSyncedAt > DAY
        val guide = syncer.epgUrlsFor(p).isNotEmpty() && guideDue(p, now)
        return if (content || guide) content to guide else null
    }

    private suspend fun run(playlistId: Long, content: Boolean, epg: Boolean) {
        var playlist: PlaylistEntity = dao.get(playlistId) ?: return
        val prefs = settings.current()
        val report: ProgressReporter = { message, fraction -> setProgress(playlistId, SyncProgress(message, fraction)) }

        var guide = epg
        var changed = false
        var contentChanged = false
        if (content || playlist.lastSyncedAt == null) {
            val result = syncer.syncContent(playlist, prefs.preferHls, report)
            dao.setContentSynced(
                id = playlistId,
                live = result.live,
                movies = result.movies,
                series = result.series,
                at = System.currentTimeMillis(),
                detectedEpg = result.detectedEpgUrl,
                // Dispatcharr reports a synthetic "now + 90 days" expiry; don't show it.
                expiresAt = result.account?.takeUnless { it.isDispatcharr }?.expiresAtMs,
                maxConnections = result.account?.maxConnections,
                serverTimezone = result.account?.serverTimezone,
                serverSoftware = result.account?.serverSoftware,
            )
            playlist = dao.get(playlistId) ?: return
            changed = true
            contentChanged = true
            onContentSynced()
            // Its guide needs importing again for channels it didn't have before, even if it isn't due.
            guide = guide || withContext(Dispatchers.IO) { syncer.guideInputs(playlist, prefs.epgDays) } != playlist.epgInputs
        }

        var epgError: String? = null
        if (guide && syncer.epgUrlsFor(playlist).isNotEmpty()) {
            try {
                if (syncer.syncEpg(playlist, prefs.epgDays, report) is GuideRefresh.Imported) changed = true
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w(TAG, "EPG sync failed for $playlistId", e)
                epgError = "TV guide: ${e.message ?: "update failed"}"
            }
        }
        dao.setSyncState(playlistId, if (epgError != null) SyncState.ERROR else SyncState.IDLE, epgError)
        if (changed) onRefreshed(playlistId, contentChanged)
    }

    private fun setProgress(id: Long, progress: SyncProgress) {
        _progress.update { it + (id to progress) }
    }

    companion object {
        private const val TAG = "SyncManager"
        private const val DAY = 24 * 60 * 60 * 1000L

        /**
         * Whether [p]'s TV guide is due to be refreshed: 12 hours after it was last refreshed (or
         * found unchanged), for changes to the schedule and the days to come. A guide that hasn't
         * changed isn't imported again, and while something plays a refresh gives way to it.
         */
        fun guideDue(p: PlaylistEntity, now: Long): Boolean {
            val refreshed = p.epgCheckedAt ?: p.epgSyncedAt ?: return true
            return now - refreshed >= DAY / 2
        }

        /** How long after the app opens or comes back what's due starts refreshing. */
        private const val LAUNCH_DELAY = 10_000L

        /** How often it checks again while the app stays open. */
        private const val CHECK_EVERY = 60 * 60 * 1000L
    }
}
