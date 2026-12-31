package app.tellycine.player

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import app.tellycine.container
import app.tellycine.core.ContentKind
import app.tellycine.data.db.HistoryEntity
import app.tellycine.data.net.DEFAULT_USER_AGENT
import app.tellycine.tv.isTelevision
import kotlinx.coroutines.launch

/**
 * Starts playback with the user's default player: the built-in one, or another app.
 * Requests that need an auth header (Dispatcharr recordings) or keys always use the built-in player,
 * as does everything while a Chromecast is connected. Downloaded movies and episodes play from
 * the device, in the built-in player. On a TV that's its own full-screen player; on a phone or
 * tablet, the player at the top of the app ([PhonePlayback]).
 */
fun Context.play(request: PlayRequest) {
    val req = withDownload(request)
    // While casting, everything goes through the built-in player, which sends it to the TV.
    val external = container.externalPlayerDefault.value && req.apiKey == null && req.localUri == null &&
        !req.hasKeys && !container.cast.isConnected()
    if (external && openExternally(req, chooser = false)) return
    if (isTelevision()) startActivity(req.toIntent(this)) else container.phonePlayback.play(req)
}

/** Points [request] at its downloaded copy, if there is one. */
private fun Context.withDownload(request: PlayRequest): PlayRequest {
    if (request.localUri != null || request.kind == ContentKind.LIVE || request.catchup) return request
    val file = container.downloads.localFile(request.playlistId, request.historyKey) ?: return request
    return request.copy(localUri = Uri.fromFile(file).toString())
}

/**
 * Opens [request] in another video app. With [chooser], Android's app picker is always
 * shown; otherwise the system resolver is used, which lets the user pick an app "Always".
 *
 * @return false if no installed app can play it.
 */
fun Context.openExternally(request: PlayRequest, chooser: Boolean): Boolean {
    if (request.hasKeys) {
        Toast.makeText(this, "This channel is protected, so it only plays in Tellycine", Toast.LENGTH_LONG).show()
        return false
    }
    val uri = Uri.parse(request.url)
    val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, mimeTypeFor(request.url))
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        // Conventions understood by VLC, MX Player, Just Player and others.
        .putExtra("title", listOfNotNull(request.title, request.subtitle).joinToString(" · "))
        .putExtra(Intent.EXTRA_TITLE, request.title)
        .putExtra("headers", headerArray(request))
        .putExtra("android.media.intent.extra.HTTP_HEADERS", Bundle().apply {
            headerPairs(request).forEach { (k, v) -> putString(k, v) }
        })
    if (!request.isLive && request.startPositionMs > 0) {
        intent.putExtra("position", request.startPositionMs.toInt()) // MX Player / VLC (ms)
    }
    val launch = if (chooser) Intent.createChooser(intent, "Open with").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) else intent
    return try {
        startActivity(launch)
        recordExternalPlay(request)
        true
    } catch (e: ActivityNotFoundException) {
        Toast.makeText(this, "No installed app can play this stream", Toast.LENGTH_SHORT).show()
        false
    }
}

/** Shares a URL as plain text through Android's share sheet. */
fun Context.shareUrl(label: String, url: String) {
    val send = Intent(Intent.ACTION_SEND)
        .setType("text/plain")
        .putExtra(Intent.EXTRA_SUBJECT, label)
        .putExtra(Intent.EXTRA_TEXT, url)
    startActivity(Intent.createChooser(send, "Share stream URL").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}

/** The YouTube app for Android TV, which an ordinary YouTube link may not reach on its own. */
private const val YOUTUBE_TV = "com.google.android.youtube.tv"

/**
 * Opens a trailer ([url], a YouTube watch address) in the YouTube app, or failing that a browser.
 * On a [tv], the TV's YouTube app is asked first.
 */
fun Context.openTrailer(url: String, tv: Boolean) {
    val view = Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    val attempts = listOfNotNull(if (tv) Intent(view).setPackage(YOUTUBE_TV) else null, view)
    for (intent in attempts) {
        try {
            startActivity(intent)
            return
        } catch (_: ActivityNotFoundException) {
            // Try the next way, if there is one.
        }
    }
    Toast.makeText(this, "Install YouTube to watch trailers", Toast.LENGTH_LONG).show()
}

private fun headerPairs(request: PlayRequest): List<Pair<String, String>> = buildList {
    add("User-Agent" to (request.userAgent?.ifBlank { null } ?: DEFAULT_USER_AGENT))
    request.referrer?.ifBlank { null }?.let { add("Referer" to it) }
    request.origin?.ifBlank { null }?.let { add("Origin" to it) }
}

private fun headerArray(request: PlayRequest): Array<String> =
    headerPairs(request).flatMap { listOf(it.first, it.second) }.toTypedArray()

private fun mimeTypeFor(url: String): String {
    val path = Uri.parse(url).path?.lowercase().orEmpty()
    return when {
        path.endsWith(".m3u8") || path.endsWith(".m3u") -> "application/x-mpegURL"
        path.endsWith(".mpd") -> "application/dash+xml"
        path.endsWith(".mkv") -> "video/x-matroska"
        path.endsWith(".mp4") || path.endsWith(".m4v") -> "video/mp4"
        path.endsWith(".ts") -> "video/mp2t"
        else -> "video/*"
    }
}

/** Keeps "recently watched" useful when playback happens in another app. */
private fun Context.recordExternalPlay(request: PlayRequest) {
    if (request.catchup || request.historyKey.isBlank()) return
    val c = container
    c.appScope.launch {
        c.content.touchHistory(
            HistoryEntity(
                playlistId = request.playlistId,
                itemKey = request.historyKey,
                kind = request.kind,
                streamId = request.streamId,
                title = request.title,
                subtitle = if (request.kind == ContentKind.LIVE) null else request.subtitle,
                artwork = request.artwork,
                url = request.url,
                positionMs = 0,
                durationMs = 0,
                lastWatchedAt = System.currentTimeMillis(),
            )
        )
    }
}
