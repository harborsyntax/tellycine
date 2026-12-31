package app.tellycine.screenshots

import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Documentation screenshot of the phone's grid TV guide. */
@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = RobolectricDeviceQualifiers.Pixel7)
class PhoneGuideScreenshots {

    @get:Rule
    val compose = screenshotRule()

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
