package app.tellycine.screenshots

import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.RectF
import androidx.activity.ComponentActivity
import androidx.arch.core.executor.ArchTaskExecutor
import androidx.arch.core.executor.DefaultTaskExecutor
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.printToString
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.rules.ActivityScenarioRule
import app.tellycine.TellycineApp
import app.tellycine.data.settings.ThemeMode
import app.tellycine.player.PhonePlayerHost
import app.tellycine.player.PlayRequest
import app.tellycine.tv.TellycineTvTheme
import app.tellycine.tv.TvApp
import app.tellycine.tv.isTelevision
import app.tellycine.ui.TellycineNavHost
import app.tellycine.ui.theme.TellycineTheme
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import kotlinx.coroutines.Dispatchers
import org.robolectric.Shadows.shadowOf
import org.robolectric.shadows.ShadowDialog
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.atomic.AtomicInteger

typealias ComposeRule = AndroidComposeTestRule<ActivityScenarioRule<ComponentActivity>, ComponentActivity>

/**
 * The rule for tests that take screenshots. Compose's usual one carries on wherever a coroutine was
 * resumed, so what a screen loads was shown from Room's own threads, several at once, and now and then
 * an update was lost and part of the picture never drawn. This one keeps it on the test's thread, as the
 * app does. Effects then run as the clock moves rather than at once, so wait for what they do.
 */
@OptIn(ExperimentalTestApi::class)
fun screenshotRule(): ComposeRule = createAndroidComposeRule<ComponentActivity>(StandardTestDispatcher())

/**
 * Counts the database's work, all of which Room hands to its ArchTaskExecutor, as Compose doesn't wait
 * for it: it's idle while a screen it has drawn is still loading.
 */
private object DatabaseWork : DefaultTaskExecutor() {
    private val begun = AtomicInteger()
    private val finished = AtomicInteger()

    /** How much there has been so far. */
    val count: Int get() = begun.get()
    /** Whether none is under way. What it was for has been handed its result by then. */
    val isDone: Boolean get() = finished.get() == begun.get()

    override fun executeOnDiskIO(runnable: Runnable) {
        begun.incrementAndGet()
        super.executeOnDiskIO {
            try {
                runnable.run()
            } finally {
                finished.incrementAndGet()
            }
        }
    }
}

/**
 * Makes the test device say it's a TV, as the TV qualifiers alone don't, so playing opens the TV's
 * full-screen player rather than the phone's.
 */
fun beATelevision() {
    shadowOf(ApplicationProvider.getApplicationContext<TellycineApp>().packageManager).setSystemFeature(PackageManager.FEATURE_LEANBACK, true)
}

/**
 * Drives the real app UI through screens and saves PNGs to docs/images/screens/, in the dark
 * theme with rounded corners like a device screen.
 */
@OptIn(ExperimentalRoborazziApi::class)
class ScreenshotDriver(private val compose: ComposeRule) {
    private var theme by mutableStateOf(ThemeMode.DARK)
    /** Stands in for the phone's picture-in-picture window, as MainActivity reports it. */
    var inPip by mutableStateOf(false)
    val app: TellycineApp get() = ApplicationProvider.getApplicationContext()

    init {
        ArchTaskExecutor.getInstance().setDelegate(DatabaseWork)
    }

    /**
     * Starts the phone interface on the demo playlist, after [afterSeed] has had a chance to change
     * it, with the player that docks at the top as in MainActivity ([onFullScreen] stands in for
     * turning the phone). It waits for [ready] to show, if anything.
     */
    fun launch(onFullScreen: (Boolean) -> Unit = {}, ready: String? = "Live TV", afterSeed: (playlistId: Long) -> Unit = {}) {
        afterSeed(DemoData.seed(app.container))
        compose.setContent {
            TellycineTheme(themeMode = theme, dynamicColor = false) {
                PhonePlayerHost(app.container.phonePlayback, inPip = inPip, pipSupported = true, onFullScreen = onFullScreen, onEnterPip = {}) {
                    TellycineNavHost()
                }
            }
        }
        ready?.let(::waitForText)
    }

    /** Starts the TV interface instead of the phone one. */
    fun launchTv(afterSeed: (playlistId: Long) -> Unit = {}) {
        afterSeed(DemoData.seed(app.container))
        compose.setContent {
            TellycineTvTheme { TvApp() }
        }
        waitForText("Metro News 24")
    }

    /**
     * What the last tap or OK started playing: on a TV, in the player screen it opened; on a phone,
     * in the player at the top of the app.
     */
    fun playing(): PlayRequest {
        if (app.isTelevision()) return PlayRequest.fromIntent(shadowOf(app).nextStartedActivity)!!
        compose.waitUntil(5_000) { app.container.phonePlayback.engine?.request != null }
        return app.container.phonePlayback.engine!!.request!!
    }

    /** Presses a remote-control key [times] times on whatever has focus. */
    @OptIn(ExperimentalTestApi::class)
    fun press(key: Key, times: Int = 1) {
        repeat(times) {
            // The newest window (an open dialog or panel) has the focus.
            val roots = compose.onAllNodes(isRoot())
            roots[roots.fetchSemanticsNodes().size - 1].performKeyInput { pressKey(key) }
            compose.waitForIdle()
        }
    }

    /** Presses [key] until [text] shows up, at most [limit] times. */
    fun pressUntil(key: Key, text: String, limit: Int = 20) {
        repeat(limit) {
            if (compose.onAllNodesWithText(text, substring = true, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()) return
            press(key)
        }
        waitForText(text)
    }

    /**
     * Opens a screen from the TV side menu: Back opens the menu (from the guide, Back opens its
     * categories first, and again the menu), then its item is chosen.
     */
    fun tvTab(label: String, expect: String) {
        // Not there until Back has closed a screen that covered it.
        waitFor(tvMenuItem, "the side menu")
        repeat(2) {
            if (isShown(tvMenuItem and isFocused())) return@repeat
            val from = focused()
            back()
            compose.waitUntil(15_000) { focused() != from }
            compose.waitForIdle()
        }
        tvClick(label)
        waitForText(expect)
    }

    /** An item of the TV side menu, whose names only show while it's open. */
    private val tvMenuItem = isSelectable() and hasAnyAncestor(SemanticsMatcher.keyIsDefined(SemanticsProperties.SelectableGroup))

    private fun focused(): Int? = compose.onAllNodes(isFocused()).fetchSemanticsNodes().firstOrNull()?.id

    private fun isShown(matcher: SemanticsMatcher, useUnmergedTree: Boolean = false) =
        compose.onAllNodes(matcher, useUnmergedTree).fetchSemanticsNodes().isNotEmpty()

    private fun tvControl(text: String) = (hasText(text, substring = true) or hasContentDescription(text, substring = true)) and hasClickAction()

    /**
     * Activates a TV control by its text, or its label if it's an icon. TV controls answer the
     * remote, not touch, so this uses the click action.
     */
    fun tvClick(text: String) {
        val control = tvControl(text)
        waitFor(control, "a control labelled \"$text\"")
        compose.onAllNodes(control).onFirst().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
    }

    fun applyTheme(mode: ThemeMode) {
        theme = mode
        compose.waitForIdle()
    }

    fun setLibraryGrouping(enabled: Boolean) {
        runBlocking(Dispatchers.IO) { app.container.settings.setLibraryGroupByCategory(enabled) }
        compose.waitForIdle()
    }

    // Unmerged: some components (e.g. the extended FAB) don't expose their label when merged.
    fun waitForText(text: String, timeoutMs: Long = 15_000) =
        waitFor(hasText(text, substring = true), "\"$text\"", useUnmergedTree = true, timeoutMs = timeoutMs)

    private fun waitFor(matcher: SemanticsMatcher, what: String, useUnmergedTree: Boolean = false, timeoutMs: Long = 15_000) {
        try {
            compose.waitUntil(timeoutMs) { isShown(matcher, useUnmergedTree) }
        } catch (e: Throwable) {
            // Include what is on screen, so CI logs show why it never appeared.
            val tree = runCatching { compose.onRoot().printToString(maxDepth = 30) }.getOrElse { "<no tree: $it>" }
            throw AssertionError("Timed out waiting for $what. Screen:\n$tree", e)
        }
        compose.waitForIdle()
    }

    fun click(text: String) {
        waitForText(text)
        compose.onAllNodesWithText(text, useUnmergedTree = true).onFirst().performClick()
        compose.waitForIdle()
    }

    /** Opens a screen from the phone's tabs, once Back has closed any screen that covered them. */
    fun openTab(label: String, expect: String) {
        // The tab itself, as other screens have the same words: search can be narrowed to Movies.
        val tab = hasText(label) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
        waitFor(tab, "the tab \"$label\"")
        compose.onNode(tab).performClick()
        waitForText(expect)
    }

    /** Types into the first text field, once there is one. */
    fun type(text: String) {
        waitFor(hasSetTextAction(), "a text field")
        compose.onAllNodes(hasSetTextAction()).onFirst().performTextInput(text)
    }

    /**
     * Presses Back: on the topmost dialog or panel if one is open, which it waits to see closed,
     * otherwise on the screen.
     */
    fun back() {
        val dialog = ShadowDialog.getLatestDialog()?.takeIf { it.isShowing }
        compose.runOnUiThread { if (dialog != null) dialog.onBackPressed() else compose.activity.onBackPressedDispatcher.onBackPressed() }
        if (dialog != null) compose.waitUntil(15_000) { !dialog.isShowing }
        compose.waitForIdle()
    }

    /**
     * Waits until the screen shows all it loads and has come to rest: until a second of its time goes by
     * without it asking the database for anything more, as showing one thing can start loading another.
     */
    private fun waitForLoaded() {
        compose.waitUntil(15_000) {
            val before = DatabaseWork.count
            compose.waitUntil(15_000) { DatabaseWork.isDone }
            compose.waitForIdle()
            compose.mainClock.advanceTimeBy(1_000)
            compose.waitForIdle()
            DatabaseWork.count == before
        }
    }

    fun shot(name: String) {
        waitForLoaded()
        val file = File("../docs/images/screens/$name.png")
        captureScreenRoboImage(file.path)
        roundCorners(file)
    }

    /**
     * Saves the screen for the Google Play listing, as images/[path].png under [STORE_IMAGES]:
     * square corners and no transparency, which Play doesn't accept.
     */
    fun storeShot(path: String) {
        waitForLoaded()
        val file = File("../$STORE_IMAGES/$path.png")
        file.parentFile?.mkdirs()
        captureScreenRoboImage(file.path)
        val source = BitmapFactory.decodeFile(file.path)
        val out = Bitmap.createBitmap(source.width, source.height, Bitmap.Config.ARGB_8888)
        Canvas(out).apply {
            drawColor(android.graphics.Color.BLACK)
            drawBitmap(source, 0f, 0f, null)
        }
        out.setHasAlpha(false)
        FileOutputStream(file).use { out.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    /** Makes the corners transparent, with a radius proportional to the shorter side. */
    private fun roundCorners(file: File) {
        val source = BitmapFactory.decodeFile(file.path)
        val w = source.width.toFloat()
        val h = source.height.toFloat()
        val radius = minOf(w, h) * CORNER_FRACTION
        val out = Bitmap.createBitmap(source.width, source.height, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(out)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        canvas.drawRoundRect(RectF(0f, 0f, w, h), radius, radius, paint)
        // Keep the screenshot only where the rounded shape was drawn (anti-aliased edges included).
        paint.xfermode = PorterDuffXfermode(PorterDuff.Mode.SRC_IN)
        canvas.drawBitmap(source, 0f, 0f, paint)
        FileOutputStream(file).use { out.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    companion object {
        private const val CORNER_FRACTION = 0.06f
        /** The Play listing, in the layout fastlane and F-Droid read. */
        const val STORE_IMAGES = "fastlane/metadata/android/en-GB/images"
    }
}
