package app.tellycine

import android.app.Activity
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith

/** The app is on screen from its first screen starting to its last one stopping, turning round or not. */
@RunWith(AndroidJUnit4::class)
class ShownTest {
    private class Screen(var turning: Boolean = false) : Activity() {
        override fun isChangingConfigurations() = turning
    }

    @Test
    fun onScreenAndOffIt() {
        val said = ArrayList<Boolean>()
        val shown = Shown { said += it }
        val guide = Screen()
        val player = Screen()

        shown.onActivityStarted(guide)
        assertEquals(listOf(true), said)
        // The player opens over the guide, and closes again.
        shown.onActivityStarted(player)
        shown.onActivityStopped(guide)
        shown.onActivityStarted(guide)
        shown.onActivityStopped(player)
        assertEquals(listOf(true), said)
        // A phone turned round: the screen stops and starts again.
        guide.turning = true
        shown.onActivityStopped(guide)
        val turned = Screen()
        shown.onActivityStarted(turned)
        assertEquals(listOf(true), said)
        // Home.
        shown.onActivityStopped(turned)
        assertEquals(listOf(true, false), said)
        // And back.
        shown.onActivityStarted(turned)
        assertEquals(listOf(true, false, true), said)
    }
}
