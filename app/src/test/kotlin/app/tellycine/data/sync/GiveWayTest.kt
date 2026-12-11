package app.tellycine.data.sync

import org.junit.Assert.assertEquals
import org.junit.Test

/** While something plays, refreshes rest between steps and download slowly; otherwise they don't. */
class GiveWayTest {
    private var nanos = 0L
    private var playing = true
    private val rests = ArrayList<Long>()

    private fun pacer() = Pacer(share = 0.25, busy = { playing }, clock = { nanos }, rest = { ms -> rests += ms; nanos += ms * MS })

    @Test
    fun aRefreshWorksAQuarterOfTheTimeWhileSomethingPlays() {
        val pacer = pacer()
        nanos += 100 * MS
        pacer.step()
        // Three times as long as the step took.
        assertEquals(listOf(300L), rests)
        nanos += 40 * MS
        pacer.step()
        assertEquals(listOf(300L, 120L), rests)
    }

    @Test
    fun andDoesntRestWhenNothingPlays() {
        val pacer = pacer()
        playing = false
        nanos += 100 * MS
        pacer.step()
        assertEquals(emptyList<Long>(), rests)
        // Only the work done since it last stepped counts, once something plays.
        playing = true
        nanos += 10 * MS
        pacer.step()
        assertEquals(listOf(30L), rests)
    }

    @Test
    fun aLongStepRestsNoMoreThanFiveSeconds() {
        val pacer = pacer()
        nanos += 60_000 * MS
        pacer.step()
        assertEquals(listOf(5_000L), rests)
    }

    @Test
    fun downloadsKeepToAMegabyteASecondWhileSomethingPlays() {
        val throttle = Throttle(bytesPerSecond = 1_000_000, busy = { playing }, clock = { nanos })
        // Half a megabyte at once: half a second's worth.
        assertEquals(500L, throttle.took(500_000))
        nanos += 200 * MS
        assertEquals(800L, throttle.took(500_000))
        // Having waited, the next is due when it's read.
        nanos += 800 * MS
        assertEquals(0L, throttle.took(0))
        // Two downloads at once share the megabyte.
        assertEquals(250L, throttle.took(250_000))
        assertEquals(500L, throttle.took(250_000))
    }

    @Test
    fun andGoAsFastAsTheyCanWhenNothingPlays() {
        val throttle = Throttle(bytesPerSecond = 1_000_000, busy = { playing }, clock = { nanos })
        playing = false
        assertEquals(0L, throttle.took(50_000_000))
        // What was downloaded before doesn't count once something plays.
        playing = true
        nanos += 10 * MS
        assertEquals(100L, throttle.took(100_000))
    }

    private companion object {
        const val MS = 1_000_000L
    }
}
