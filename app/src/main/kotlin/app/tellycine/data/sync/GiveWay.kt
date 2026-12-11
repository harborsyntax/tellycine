package app.tellycine.data.sync

import kotlinx.coroutines.delay
import java.util.concurrent.atomic.AtomicInteger

/**
 * Whether something is playing in the app (or loading to play): refreshes give way to it, so a
 * channel doesn't stutter while a guide downloads and imports. Each player says when it starts
 * and stops ([began], [ended]).
 */
object Playing {
    private val players = AtomicInteger()

    val now: Boolean get() = players.get() > 0

    fun began() {
        players.incrementAndGet()
    }

    fun ended() {
        players.updateAndGet { maxOf(0, it - 1) }
    }
}

/**
 * Spreads a refresh's work out while something is playing: after each [step], it rests for
 * longer than the step took, so the refresh works [share] of the time and the processor, memory
 * and storage are mostly the player's. When nothing is playing it doesn't rest.
 *
 * For one thread's work, such as a guide being read and stored a few thousand programmes at a time.
 */
class Pacer(
    private val share: Double = SHARE,
    private val busy: () -> Boolean = { Playing.now },
    private val clock: () -> Long = System::nanoTime,
    private val rest: (Long) -> Unit = { Thread.sleep(it) },
) {
    private var since = clock()

    /** A step of the work is done: rests, if something is playing, before the next. */
    fun step() {
        val worked = clock() - since
        if (busy()) {
            val ms = (worked / 1_000_000.0 * (1 - share) / share).toLong().coerceAtMost(MAX_REST_MS)
            if (ms > 0) rest(ms)
        }
        since = clock()
    }

    companion object {
        /** A quarter of the time: a guide that takes a minute takes about four while you watch. */
        const val SHARE = 0.25
        private const val MAX_REST_MS = 5_000L
    }
}

/**
 * Keeps refresh downloads to [bytesPerSecond] between them while something is playing, so they
 * don't crowd out the stream on the network. When nothing is playing, they go as fast as they can.
 * Shared by downloads running at once.
 */
class Throttle(
    private val bytesPerSecond: Long = BYTES_PER_SECOND,
    private val busy: () -> Boolean = { Playing.now },
    private val clock: () -> Long = System::nanoTime,
) {
    private var since = 0L
    private var bytes = 0L
    private var limiting = false

    /** How long to wait, in milliseconds, after [n] more bytes have been downloaded. */
    fun took(n: Long): Long = synchronized(this) {
        val now = clock()
        if (!busy()) {
            limiting = false
            return 0
        }
        if (!limiting) {
            limiting = true
            since = now
            bytes = 0
        }
        bytes += n
        val due = since + bytes * 1_000_000_000 / bytesPerSecond
        maxOf(0, (due - now) / 1_000_000)
    }

    /** Waits as long as [took] says. */
    suspend fun pace(n: Long) {
        val ms = took(n)
        if (ms > 0) delay(ms)
    }

    companion object {
        /** 1 MB a second (8 Mbit/s): a 100 MB guide in under two minutes. */
        const val BYTES_PER_SECOND = 1024L * 1024
    }
}
