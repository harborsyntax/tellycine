package app.tellycine.screenshots

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import kotlinx.coroutines.test.StandardTestDispatcher
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The phone's grid TV guide, apart from the other screenshots for its rule. Compose's usual one carries on
 * wherever a coroutine was resumed, so what the rows load was shown from Room's own threads, several at
 * once, and now and then a row was never drawn. This one keeps it on the test's thread, as the app does.
 */
@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = RobolectricDeviceQualifiers.Pixel7)
class PhoneGuideScreenshots {

    @OptIn(ExperimentalTestApi::class)
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>(StandardTestDispatcher())

    /** The grid TV guide, which Live TV offers in landscape. */
    @Test
    @Config(qualifiers = "+land")
    fun tvGuideGrid() {
        val d = ScreenshotDriver(compose)
        d.launch()
        d.openTab("Live TV", "Metro News 24")
        compose.onNodeWithContentDescription("TV guide view").performClick()
        // The choice is saved first; the toggle flips once the grid is showing.
        compose.waitUntil(15_000) { compose.onAllNodesWithContentDescription("List view").fetchSemanticsNodes().isNotEmpty() }
        d.waitForText("World Tonight")
        d.shot("tv-guide-grid")
    }
}
