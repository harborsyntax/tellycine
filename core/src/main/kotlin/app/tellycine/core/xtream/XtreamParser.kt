package app.tellycine.core.xtream

import app.tellycine.core.ReleaseDates
import app.tellycine.core.YouTube
import com.google.gson.stream.JsonReader
import com.google.gson.stream.JsonToken
import com.google.gson.stream.MalformedJsonException
import java.io.EOFException
import java.io.IOException
import java.io.Reader

/** What a server sent instead of a list: a web page, an error, or nothing at all. */
class NotAListException : IOException("The server's answer isn't a list")

/**
 * Streaming parser for the Xtream Codes `player_api.php` JSON API.
 *
 * Panels are notoriously inconsistent (numbers as strings, empty strings for nulls,
 * objects instead of arrays...), so every value is read loosely.
 */
class XtreamParser {

    fun parseAccount(reader: Reader): XtreamAccount {
        val root = JsonReader(reader).apply { isLenient = true }.use { readValue(it) } as? Map<*, *>
            ?: return XtreamAccount(false, null, "Unexpected response", null, null, null, emptyList(), null)
        val user = root["user_info"] as? Map<*, *> ?: emptyMap<String, Any?>()
        val server = root["server_info"] as? Map<*, *> ?: emptyMap<String, Any?>()
        val formats = (user["allowed_output_formats"] as? List<*>)?.mapNotNull { it?.toString() }.orEmpty()
        return XtreamAccount(
            authenticated = user.int("auth") == 1,
            status = user.str("status"),
            message = user.str("message"),
            expiresAtMs = user.long("exp_date")?.let { it * 1000 },
            maxConnections = user.int("max_connections"),
            activeConnections = user.int("active_cons"),
            allowedOutputFormats = formats,
            serverTimezone = server.str("timezone"),
            // Dispatcharr answers with message "Dispatcharr XC API".
            serverSoftware = XtreamAccount.SOFTWARE_DISPATCHARR.takeIf {
                user.str("message")?.contains(it, ignoreCase = true) == true
            },
        )
    }

    /**
     * What a server's answer to `player_api.php` ([body]) says about its Xtream Codes API: none, one
     * that didn't accept the login (or wasn't given one), or one that did.
     */
    fun apiStatus(body: String): XtreamApi {
        val root = runCatching { JsonReader(body.reader()).apply { isLenient = true }.use { readValue(it) } }.getOrNull()
        val user = (root as? Map<*, *>)?.get("user_info") ?: return XtreamApi.NONE
        return if ((user as? Map<*, *>)?.int("auth") == 1) XtreamApi.WORKS else XtreamApi.OFFERED
    }

    /** Parses `get_live_categories` and the like. Throws [NotAListException] if it isn't a list. */
    fun parseCategories(reader: Reader, onCategory: (XtreamCategory) -> Unit) {
        forEachObject(reader) { obj ->
            val id = obj.str("category_id") ?: return@forEachObject false
            onCategory(
                XtreamCategory(
                    id = id,
                    name = obj.str("category_name") ?: id,
                    parentId = obj.str("parent_id")?.takeIf { it != "0" },
                )
            )
            true
        }
    }

    /**
     * Parses `get_live_streams`, `get_vod_streams` or `get_series`. Throws [NotAListException] if it
     * isn't a list, in which case [onItem] hasn't been called.
     */
    fun parseItems(reader: Reader, onItem: (XtreamItem) -> Unit) {
        forEachObject(reader) { obj ->
            val id = obj.str("stream_id") ?: obj.str("series_id") ?: return@forEachObject false
            onItem(
                XtreamItem(
                    id = id,
                    name = obj.str("name") ?: obj.str("title") ?: id,
                    icon = obj.str("stream_icon") ?: obj.str("cover"),
                    categoryId = obj.str("category_id"),
                    epgChannelId = obj.str("epg_channel_id"),
                    containerExtension = obj.str("container_extension"),
                    num = obj.int("num"),
                    rating = obj.double("rating_5based")?.let { it * 2 } ?: obj.double("rating"),
                    addedMs = obj.long("added")?.let { it * 1000 },
                    updatedMs = obj.long("last_modified")?.let { it * 1000 },
                    plot = obj.str("plot"),
                    year = obj.str("year") ?: obj.str("releaseDate")?.take(4) ?: obj.str("release_date")?.take(4),
                    released = ReleaseDates.first(
                        obj.str("releaseDate"), obj.str("release_date"), obj.str("releasedate"), obj.str("year"),
                    ),
                    genre = obj.str("genre"),
                    catchupDays = if (obj.int("tv_archive") == 1) obj.int("tv_archive_duration") else null,
                    backdrop = obj.backdrops().firstOrNull(),
                    tmdbId = obj.tmdbId(),
                )
            )
            true
        }
    }

    fun parseSeriesInfo(reader: Reader): XtreamSeriesInfo {
        val root = JsonReader(reader).apply { isLenient = true }.use { readValue(it) } as? Map<*, *> ?: emptyMap<String, Any?>()
        val info = root["info"] as? Map<*, *> ?: emptyMap<String, Any?>()

        val seasons = LinkedHashMap<Int, XtreamSeason>()
        (root["seasons"] as? List<*>)?.forEach { s ->
            val m = s as? Map<*, *> ?: return@forEach
            val num = m.int("season_number") ?: return@forEach
            seasons[num] = XtreamSeason(num, m.str("name"), m.str("cover_big") ?: m.str("cover"))
        }

        val episodes = ArrayList<XtreamEpisode>()
        fun addEpisode(raw: Any?, seasonHint: Int?) {
            val m = raw as? Map<*, *> ?: return
            val id = m.str("id") ?: return
            val epInfo = m["info"] as? Map<*, *> ?: emptyMap<String, Any?>()
            val season = m.int("season") ?: seasonHint ?: 1
            episodes += XtreamEpisode(
                id = id,
                season = season,
                episodeNum = m.int("episode_num") ?: (episodes.count { it.season == season } + 1),
                title = m.str("title") ?: "Episode ${m.str("episode_num") ?: ""}".trim(),
                containerExtension = m.str("container_extension"),
                image = epInfo.str("movie_image") ?: epInfo.str("cover_big"),
                plot = epInfo.str("plot"),
                durationSecs = epInfo.int("duration_secs"),
                rating = epInfo.double("rating"),
            )
        }
        when (val eps = root["episodes"]) {
            is Map<*, *> -> eps.forEach { (key, list) ->
                val hint = key?.toString()?.toIntOrNull()
                (list as? List<*>)?.forEach { addEpisode(it, hint) }
            }
            is List<*> -> eps.forEach { item ->
                if (item is List<*>) item.forEach { addEpisode(it, null) } else addEpisode(item, null)
            }
        }
        episodes.sortWith(compareBy({ it.season }, { it.episodeNum }))
        for (ep in episodes) {
            if (ep.season !in seasons) seasons[ep.season] = XtreamSeason(ep.season, null, null)
        }

        return XtreamSeriesInfo(
            name = info.str("name"),
            cover = info.str("cover"),
            backdrops = info.backdrops(),
            plot = info.str("plot"),
            cast = info.str("cast"),
            director = info.str("director"),
            genre = info.str("genre"),
            releaseDate = info.str("releaseDate") ?: info.str("release_date"),
            rating = info.double("rating"),
            trailer = YouTube.trailerUrl(info.str("youtube_trailer") ?: info.str("trailer")),
            seasons = seasons.toSortedMap(),
            episodes = episodes,
            tmdbId = info.tmdbId(),
        )
    }

    fun parseVodInfo(reader: Reader): XtreamVodInfo {
        val root = JsonReader(reader).apply { isLenient = true }.use { readValue(it) } as? Map<*, *> ?: emptyMap<String, Any?>()
        val info = root["info"] as? Map<*, *> ?: emptyMap<String, Any?>()
        val data = root["movie_data"] as? Map<*, *> ?: emptyMap<String, Any?>()
        return XtreamVodInfo(
            name = info.str("name") ?: data.str("name"),
            cover = info.str("movie_image") ?: info.str("cover_big"),
            backdrops = info.backdrops(),
            plot = info.str("plot") ?: info.str("description"),
            cast = info.str("cast") ?: info.str("actors"),
            director = info.str("director"),
            genre = info.str("genre"),
            releaseDate = info.str("releasedate") ?: info.str("release_date"),
            durationSecs = info.int("duration_secs"),
            rating = info.double("rating"),
            trailer = YouTube.trailerUrl(info.str("youtube_trailer") ?: info.str("trailer")),
            containerExtension = data.str("container_extension"),
            tmdbId = info.tmdbId() ?: data.tmdbId(),
        )
    }

    /**
     * Iterates the objects of a top level array without materialising the whole array.
     * Also copes with panels that return an object keyed by id instead of an array.
     *
     * [block] says whether it could use the object. Something with nothing in it that could be used,
     * such as `{"user_info":{"auth":0}}`, isn't a list, but one with nothing in it is.
     */
    private fun forEachObject(reader: Reader, block: (Map<*, *>) -> Boolean) {
        JsonReader(reader).use { json ->
            json.isLenient = true
            var values = 0
            var used = 0
            fun next() {
                val value = readValue(json)
                values++
                if (value is Map<*, *> && block(value)) used++
            }
            val start = try {
                json.peek()
            } catch (_: EOFException) {
                throw NotAListException()
            } catch (_: MalformedJsonException) {
                throw NotAListException()
            }
            when (start) {
                JsonToken.BEGIN_ARRAY -> {
                    json.beginArray()
                    while (json.hasNext()) next()
                    json.endArray()
                }
                JsonToken.BEGIN_OBJECT -> {
                    json.beginObject()
                    while (json.hasNext()) {
                        json.nextName()
                        next()
                    }
                    json.endObject()
                }
                // How some panels say there's nothing.
                JsonToken.NULL -> json.nextNull()
                JsonToken.BOOLEAN -> if (json.nextBoolean()) throw NotAListException()
                else -> throw NotAListException()
            }
            if (values > 0 && used == 0) throw NotAListException()
        }
    }

    private fun readValue(json: JsonReader): Any? = when (json.peek()) {
        JsonToken.BEGIN_OBJECT -> {
            val map = HashMap<String, Any?>()
            json.beginObject()
            while (json.hasNext()) {
                val name = json.nextName()
                map[name] = readValue(json)
            }
            json.endObject()
            map
        }
        JsonToken.BEGIN_ARRAY -> {
            val list = ArrayList<Any?>()
            json.beginArray()
            while (json.hasNext()) list += readValue(json)
            json.endArray()
            list
        }
        JsonToken.STRING, JsonToken.NUMBER -> json.nextString()
        JsonToken.BOOLEAN -> json.nextBoolean()
        JsonToken.NULL -> {
            json.nextNull(); null
        }
        else -> {
            json.skipValue(); null
        }
    }
}

internal fun Map<*, *>.str(key: String): String? {
    val v = this[key] ?: return null
    if (v is Map<*, *> || v is List<*>) return null
    return v.toString().trim().ifEmpty { null }?.takeIf { it != "null" }
}

/** Every backdrop in `backdrop_path`: usually a list, sometimes a single address. */
internal fun Map<*, *>.backdrops(): List<String> {
    val raw = this["backdrop_path"]
    val all = if (raw is List<*>) raw else listOf(raw)
    return all.mapNotNull { it?.toString()?.trim()?.takeIf { s -> s.isNotEmpty() && s != "null" } }.distinct()
}

internal fun Map<*, *>.long(key: String): Long? {
    val s = str(key) ?: return null
    return s.toLongOrNull() ?: s.toDoubleOrNull()?.toLong()
}

internal fun Map<*, *>.int(key: String): Int? {
    val v = this[key]
    if (v is Boolean) return if (v) 1 else 0
    return long(key)?.toInt()
}

internal fun Map<*, *>.double(key: String): Double? = str(key)?.replace(',', '.')?.toDoubleOrNull()

/** The TMDB id panels give as `tmdb` or `tmdb_id`, when it's a real one. */
internal fun Map<*, *>.tmdbId(): Int? = (long("tmdb") ?: long("tmdb_id"))?.takeIf { it in 1..Int.MAX_VALUE }?.toInt()
