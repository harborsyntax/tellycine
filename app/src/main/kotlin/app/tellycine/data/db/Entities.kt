package app.tellycine.data.db

import androidx.room.ColumnInfo
import androidx.room.Embedded
import androidx.room.Entity
import androidx.room.Index
import androidx.room.PrimaryKey
import app.tellycine.core.ContentKind
import app.tellycine.core.sports.AiringKind
import app.tellycine.core.sports.Sport
import java.util.Locale

enum class PlaylistType { M3U_URL, M3U_FILE, XTREAM }

enum class SyncState { IDLE, SYNCING, ERROR }

@Entity(tableName = "playlists")
data class PlaylistEntity(
    @PrimaryKey(autoGenerate = true) val id: Long = 0,
    val name: String,
    val type: PlaylistType,
    /** M3U URL, content:// URI for local files, or the Xtream server address. */
    val url: String,
    val username: String = "",
    val password: String = "",
    /** XMLTV guide URLs you added, one per line (see GuideUrls). They replace [detectedEpgUrl] unless [epgCombine]. */
    val epgUrl: String = "",
    /** The playlist's own guide: named in the M3U header (`url-tvg`), or the Xtream provider's. */
    val detectedEpgUrl: String = "",
    /** Load [detectedEpgUrl] as well as the guides in [epgUrl], rather than instead of them. */
    @ColumnInfo(defaultValue = "0")
    val epgCombine: Boolean = false,
    val userAgent: String = "",
    val createdAt: Long = System.currentTimeMillis(),
    val lastSyncedAt: Long? = null,
    /** When its TV guide was last imported. */
    val epgSyncedAt: Long? = null,
    /** When its TV guide was last refreshed: imported, or found unchanged. */
    val epgCheckedAt: Long? = null,
    /** What the guide was last imported for (channels, catch-up, days kept and guides; see PlaylistSyncer). */
    val epgInputs: String? = null,
    /** Whether that import left out programmes beyond the days kept, which a later one would add. */
    @ColumnInfo(defaultValue = "0")
    val epgTrimmed: Boolean = false,
    /** Until when most of its channels have programmes, as of that import. */
    val epgCoveredUntil: Long? = null,
    val syncState: SyncState = SyncState.IDLE,
    val syncMessage: String? = null,
    val liveCount: Int = 0,
    val movieCount: Int = 0,
    val seriesCount: Int = 0,
    val programmeCount: Int = 0,
    val expiresAt: Long? = null,
    /** Connection limit reported by an Xtream server at the last refresh. */
    val maxConnections: Int? = null,
    /** Connection limit entered by the user; overrides [maxConnections]. */
    val connectionLimit: Int? = null,
    /** IANA zone reported by an Xtream server; catch-up start times are expressed in it. */
    val serverTimezone: String? = null,
    /** Server software when it identifies itself, e.g. "Dispatcharr". */
    val serverSoftware: String? = null,
    /** When false, movies and series are neither downloaded nor shown. */
    @ColumnInfo(defaultValue = "1")
    val vodEnabled: Boolean = true,
    /** Dispatcharr REST API key, used for DVR recordings. Null when not connected. */
    val dvrApiKey: String? = null,
    /** Dispatcharr user the API key belongs to (display only). */
    val dvrUsername: String? = null,
) {
    val isDispatcharr get() = serverSoftware == app.tellycine.core.xtream.XtreamAccount.SOFTWARE_DISPATCHARR

    /** How many streams the account may play at once, if known. */
    val effectiveMaxConnections get() = connectionLimit ?: maxConnections

    /** Connected to Dispatcharr's DVR, so recordings can be listed and scheduled. */
    val hasDvr get() = isDispatcharr && !dvrApiKey.isNullOrBlank()
}

@Entity(
    tableName = "categories",
    primaryKeys = ["playlistId", "kind", "categoryId"],
    indices = [Index(value = ["playlistId", "kind", "sortOrder"])],
)
data class CategoryEntity(
    val playlistId: Long,
    val kind: ContentKind,
    val categoryId: String,
    val name: String,
    val sortOrder: Int,
    val itemCount: Int,
)

/** A live channel, a movie, or a series (whose episodes are loaded separately). */
@Entity(
    tableName = "streams",
    primaryKeys = ["playlistId", "kind", "streamId"],
    indices = [
        Index(value = ["playlistId", "kind", "sortOrder"]),
        Index(value = ["playlistId", "kind", "categoryId", "sortOrder"]),
        Index(value = ["playlistId", "epgChannelId"]),
        // Movies and series sorted by date: see VodSort.
        Index(value = ["playlistId", "kind", "addedAt"]),
        Index(value = ["playlistId", "kind", "released"]),
        Index(value = ["playlistId", "kind", "changedAt"]),
        Index(value = ["playlistId", "kind", "sortName"]),
        Index(value = ["playlistId", "kind", "aired"]),
        Index(value = ["playlistId", "kind", "tmdbRating"]),
        // Titles TMDB recommends, found in the playlists by their TMDB id.
        Index(value = ["kind", "tmdbId"]),
    ],
)
data class StreamEntity(
    val playlistId: Long,
    val kind: ContentKind,
    val streamId: String,
    val name: String,
    val sortOrder: Int,
    val categoryId: String?,
    val logo: String?,
    /** Direct playback URL. Empty for Xtream series (episodes are fetched on demand). */
    val url: String,
    /** Lower-cased XMLTV channel id used to join against [ProgrammeEntity.channelId]. */
    val epgChannelId: String? = null,
    val number: Int? = null,
    val containerExt: String? = null,
    val rating: Double? = null,
    val year: String? = null,
    val plot: String? = null,
    val genre: String? = null,
    /**
     * When the provider added it, or for movies and series without that date, when Tellycine first
     * saw it (kept across refreshes).
     */
    val addedAt: Long? = null,
    /** When the provider last changed it: for a series, usually when an episode was added. */
    val updatedAt: Long? = null,
    /** Its release date: "2023-05-01", or "2023" when only the year is known. */
    val released: String? = null,
    /** Days of archive available for catch-up; null or 0 when unsupported. */
    val catchupDays: Int? = null,
    /** M3U catch-up method (`default`, `append`, `shift`, `flussonic`); unused for Xtream. */
    val catchupType: String? = null,
    /** M3U `catchup-source` template. */
    val catchupSource: String? = null,
    val backdrop: String? = null,
    val userAgent: String? = null,
    val referrer: String? = null,
    /** `Origin` header the playlist gives for the stream. */
    val origin: String? = null,
    /** For live channels, how it's protected ([app.tellycine.core.m3u.StreamDrm.encode]), with its keys. */
    val drm: String? = null,
    /** For movies and series, the name as A–Z sorts it ([sortNameOf]). */
    val sortName: String? = if (kind == ContentKind.LIVE) null else sortNameOf(name),
    /**
     * For series, when it last gained episodes as far as Tellycine can tell: the provider's date
     * ([updatedAt]) when there is one; otherwise when Tellycine saw it gain episodes (M3U playlists),
     * or else first saw it. Worked out at each refresh ([app.tellycine.data.sync.FirstSeen]).
     */
    val changedAt: Long? = null,
    /** For series, when its latest episode aired ("2025-05-01"), from TMDB while that's turned on. */
    val aired: String? = null,
    /** The film's or series' id on TMDB: the provider's, or the one Tellycine matched. */
    val tmdbId: Int? = null,
    /** TMDB's score out of 10, and its poster (for titles without artwork), while TMDB is turned on. */
    val tmdbRating: Double? = null,
    val tmdbPoster: String? = null,
) {
    companion object {
        /** [name] as A–Z sorts it: without surrounding spaces and in lower case, so case doesn't matter. */
        fun sortNameOf(name: String): String = name.trim().lowercase(Locale.ROOT)
    }
}

/** Episodes of M3U-sourced series (Xtream episodes come from `get_series_info`). */
@Entity(
    tableName = "episodes",
    primaryKeys = ["playlistId", "episodeId"],
    indices = [Index(value = ["playlistId", "seriesId", "season", "episode"])],
)
data class EpisodeEntity(
    val playlistId: Long,
    val episodeId: String,
    val seriesId: String,
    val season: Int,
    val episode: Int,
    val title: String,
    val url: String,
    val logo: String?,
)

@Entity(
    tableName = "programmes",
    indices = [Index(value = ["playlistId", "channelId", "startMs"])],
)
data class ProgrammeEntity(
    @PrimaryKey(autoGenerate = true) val id: Long = 0,
    val playlistId: Long,
    val channelId: String,
    val startMs: Long,
    val stopMs: Long,
    val title: String,
    val description: String?,
    val category: String?,
)

/**
 * A guide being imported: its programmes are written here a few thousand at a time, and then
 * [programmes] take the ones that changed in one short transaction, so a refresh doesn't keep the
 * rest of the app waiting for the database while it reads the guide (see PlaylistSyncer).
 */
@Entity(tableName = "programmes_staging", primaryKeys = ["playlistId", "channelId", "startMs"])
data class StagedProgrammeEntity(
    val playlistId: Long,
    val channelId: String,
    val startMs: Long,
    val stopMs: Long,
    val title: String,
    val description: String?,
    val category: String?,
)

/** A guide a playlist's TV guide was last imported from, to tell next time whether it has changed. */
@Entity(tableName = "guide_sources", primaryKeys = ["playlistId", "url"])
data class GuideSourceEntity(
    val playlistId: Long,
    val url: String,
    /** What the server said identifies this version of it, if anything: its ETag and Last-Modified. */
    val etag: String?,
    val lastModified: String?,
    /** SHA-256 of the file. */
    val sha256: String,
)

@Entity(tableName = "favorites", primaryKeys = ["playlistId", "kind", "streamId"])
data class FavoriteEntity(
    val playlistId: Long,
    val kind: ContentKind,
    val streamId: String,
    val addedAt: Long = System.currentTimeMillis(),
)

@Entity(
    tableName = "history",
    primaryKeys = ["playlistId", "itemKey"],
    indices = [Index(value = ["playlistId", "lastWatchedAt"])],
)
data class HistoryEntity(
    val playlistId: Long,
    /** `LIVE:<id>`, `MOVIE:<id>` or `EPISODE:<id>`. */
    val itemKey: String,
    val kind: ContentKind,
    /** Channel / movie / series id in [StreamEntity]. */
    val streamId: String,
    val title: String,
    val subtitle: String?,
    val artwork: String?,
    val url: String,
    val positionMs: Long,
    val durationMs: Long,
    val lastWatchedAt: Long,
)

/** A live channel joined with its current programme and favourite flag. */
data class ChannelRow(
    @Embedded val stream: StreamEntity,
    val nowTitle: String?,
    val nowStart: Long?,
    val nowStop: Long?,
    val isFavorite: Boolean,
)

/** What's on now on a channel ([streamId]): nothing, when its guide has nothing at this time. */
data class NowPlaying(
    val streamId: String,
    val nowTitle: String?,
    val nowStart: Long?,
    val nowStop: Long?,
)

data class CatchupWindow(val epgChannelId: String, val days: Int)

/** A category the user unticked; kept separately so it survives playlist refreshes. */
@Entity(tableName = "hidden_categories", primaryKeys = ["playlistId", "kind", "categoryId"])
data class HiddenCategoryEntity(
    val playlistId: Long,
    val kind: ContentKind,
    val categoryId: String,
)

data class CategoryVisibility(
    @Embedded val category: CategoryEntity,
    val hidden: Boolean,
)

/** A history entry joined with its stream's category and position in the playlist (null if the stream is gone). */
data class HistoryRow(
    @Embedded val history: HistoryEntity,
    val categoryId: String?,
    val sortOrder: Int?,
    val number: Int?,
)

enum class DownloadStatus {
    QUEUED, RUNNING, PAUSED, COMPLETED, FAILED;

    val isActive get() = this == QUEUED || this == RUNNING || this == PAUSED
}

/** A movie or episode saved to the device through Android's download manager. */
@Entity(tableName = "downloads", primaryKeys = ["playlistId", "itemKey"])
data class DownloadEntity(
    val playlistId: Long,
    /** History key (`MOVIE:<id>` or `EPISODE:<id>`), so playback shares resume points with streaming. */
    val itemKey: String,
    val kind: ContentKind,
    /** Movie id, or the series id for episodes. */
    val streamId: String,
    val title: String,
    val subtitle: String?,
    val artwork: String?,
    val sourceUrl: String,
    val userAgent: String?,
    val referrer: String?,
    val filePath: String,
    /** Id in Android's [android.app.DownloadManager]. */
    val systemId: Long,
    val status: DownloadStatus,
    val bytesDownloaded: Long,
    /** -1 until the server reports a size. */
    val bytesTotal: Long,
    /** Why a download failed or is paused, in words. */
    val error: String?,
    val createdAt: Long,
    val completedAt: Long?,
)

/** A movie's or series' poster: the playlist's, or else TMDB's. */
val StreamEntity.artwork: String? get() = logo ?: tmdbPoster

/** A movie's or series' score out of 10: TMDB's, or else the playlist's. */
val StreamEntity.score: Double? get() = tmdbRating ?: rating

/**
 * What TMDB has on a film or series, by its cleaned-up name and year ([titleKey], see
 * [app.tellycine.data.tmdb.TmdbUpdater.keyOf]), so playlists with the same title share one lookup.
 * Kept across refreshes, refreshed well within the six months TMDB allows.
 */
@Entity(tableName = "tmdb_titles")
data class TmdbTitleEntity(
    @PrimaryKey val titleKey: String,
    val kind: ContentKind,
    /** TMDB's id for it, or null when none matched. */
    val tmdbId: Int?,
    /** Its score out of 10, when enough people have voted for it to mean something. */
    val rating: Double?,
    /** Its poster's path, as TMDB gives it ("/abc.jpg"). */
    val poster: String?,
    /** For a series: when the latest and next episodes air ("2025-05-01"), and whether it has finished. */
    val lastAired: String?,
    val nextAired: String?,
    val ended: Boolean,
    /** When Tellycine last asked TMDB about it. */
    val checkedAt: Long,
)

/** A title's page on TMDB as it was fetched (JSON), once someone has opened the title. */
@Entity(tableName = "tmdb_pages", primaryKeys = ["kind", "tmdbId"])
data class TmdbPageEntity(
    val kind: ContentKind,
    val tmdbId: Int,
    val json: String,
    val fetchedAt: Long,
)

/**
 * Sport on a channel, as the Sports Hub found it ([app.tellycine.data.sports.SportsIndexer]): a
 * programme in a playlist's guide, or an event a channel's name announces. A small table of its
 * own, so the hub reads a few hundred rows rather than looking through the whole guide.
 */
@Entity(
    tableName = "sport_airings",
    primaryKeys = ["playlistId", "channelId", "startMs"],
    indices = [Index(value = ["stopMs"])],
)
data class SportAiringEntity(
    val playlistId: Long,
    /** The guide channel it's on ([StreamEntity.epgChannelId]), or for an event channel "#" and its stream id. */
    val channelId: String,
    /** When it starts and ends; both 0 for an event channel whose name doesn't say when. */
    val startMs: Long,
    val stopMs: Long,
    val sport: Sport,
    val kind: AiringKind,
    /** What to call it: "Arsenal v Chelsea", "Brazilian Grand Prix". */
    val title: String,
    val competition: String?,
    val session: String?,
    /** Who's playing, when it's "A v B". */
    val home: String?,
    val away: String?,
    /** The programme's title as the guide has it, or the event channel's name. */
    val programmeTitle: String,
    /** The start of its description, to find players' names in. */
    val detail: String?,
    /** The event channel it's on; null for a programme in the guide. */
    val streamId: String?,
) {
    val isEventChannel: Boolean get() = streamId != null

    /** The programme it is, for catch-up. */
    fun programme(): ProgrammeEntity =
        ProgrammeEntity(playlistId = playlistId, channelId = channelId, startMs = startMs, stopMs = stopMs, title = programmeTitle, description = detail, category = null)
}

/**
 * How far the Sports Hub has looked through a playlist's guide: the last programme it read (a
 * refresh adds programmes after it, keeping those that haven't changed) and the rules it used.
 */
@Entity(tableName = "sport_index")
data class SportIndexEntity(
    @PrimaryKey val playlistId: Long,
    val lastProgrammeId: Long,
    val version: Int,
    /** When it last looked, and why it couldn't, if it couldn't (then it looks through it all next time). */
    @ColumnInfo(defaultValue = "0")
    val indexedAt: Long = 0,
    val error: String? = null,
)

/** What the Sports Hub found in a playlist, to say so: in Settings, and when the hub is empty. */
/** A playlist's category of channels sport was found on, and how many programmes ([airings]). */
data class SportCategory(val playlistId: Long, val categoryId: String?, val name: String?, val airings: Int)

data class SportsStatus(
    val playlistId: Long,
    val name: String,
    /** When it last looked; null if it hasn't. */
    val indexedAt: Long?,
    val error: String?,
    val programmes: Int,
    val eventChannels: Int,
)

/** The start of a programme, for finding sport in a guide without reading every description. */
data class ProgrammeHead(
    val id: Long,
    val channelId: String,
    val startMs: Long,
    val stopMs: Long,
    val title: String,
    val category: String?,
)

/** A programme's description, or its start. */
data class ProgrammeDescription(val id: Long, val description: String?)

/** A live channel's name and guide id, for finding sport by channel. */
data class LiveChannelName(val streamId: String, val name: String, val epgChannelId: String?, val category: String? = null)
