package io.github.rikardg.noido

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat.Type
import java.time.Duration
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ScreensTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()
    @Before
    fun setUp() = setUpBitmaps()

    private var showing: Showing by mutableStateOf(Showing.List)
    private var leaves = 0
    private var place
        get() = reader.place
        set(to) {
            reader.place = to
        }

    private val reader = object : Reader {
        override var place = Place(0, 0f)
        override var turning by mutableStateOf(true)
        override var hint by mutableStateOf(false)

        override fun hintSeen() {
            hint = false
        }

        override fun moved(place: Place, progress: Float) {
            this.place = place
        }

        override fun turnPages(turning: Boolean) {
            this.turning = turning
        }

        override fun leave() {
            leaves++
        }
    }

    private val restored by lazy { StateRestorationTester(compose) }

    private fun start(entries: List<Entry> = emptyList()) = restored.setContent {
        App(showing, Listed(entries), Nothing, reader)
    }

    private lateinit var document: Document

    /** Shows a document of four pages. */
    private fun read(at: Int = 0) {
        document = Document.open(fixture("comic.cbz"), ScreenSize(80.0, 160.0))
        place = Place(at, 0f)
        showing = Showing.Pages("1", document)
        start(listOf(Entry("2", "Another", 1, 1), Entry("1", "A Title", 1, 1)))
        compose.waitForIdle()
    }

    @After
    fun close() {
        if (::document.isInitialized) document.close()
    }

    private fun isMenuShown() = compose.onAllNodesWithText("A Title").fetchSemanticsNodes().isNotEmpty()

    /** Taps in the middle of the pages, and waits until it is no double tap. */
    private fun tapPages(across: Float = 0.5f) {
        compose.runOnUiThread {
            val view = pagesView()!!
            val down = SystemClock.uptimeMillis()
            for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
                val event = MotionEvent.obtain(down, down, action, view.width * across, view.height / 2f, 0)
                view.dispatchTouchEvent(event)
                event.recycle()
            }
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        }
        compose.waitForIdle()
    }

    private fun openMenu() {
        back()
        compose.waitForIdle()
        assertTrue(isMenuShown())
    }

    private val slider get() = compose.onNode(hasSetProgress())

    private fun hasSetProgress() = SemanticsMatcher.keyIsDefined(SemanticsActions.SetProgress)

    private fun sliderAt() = slider.fetchSemanticsNode().config[SemanticsProperties.ProgressBarRangeInfo].current

    private fun slideTo(page: Float) {
        slider.performSemanticsAction(SemanticsActions.SetProgress) { assertTrue(it(page)) }
        compose.waitForIdle()
    }

    private fun pagesView(): PagesView? {
        fun find(view: View): PagesView? = when (view) {
            is PagesView -> view
            is ViewGroup -> (0 until view.childCount).firstNotNullOfOrNull { find(view.getChildAt(it)) }
            else -> null
        }
        return find(compose.activity.window.decorView)
    }

    private fun back() = compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }

    private object Nothing : ListActions {
        override fun add() = Unit

        override fun stop(file: Adding) = Unit

        override fun open(entry: Entry) = Unit

        override fun remove(entry: Entry) = Unit

        override fun forgetFailures() = Unit

        override fun cover(id: String) = null
    }

    @Test
    fun theAppStartsWithTheList() {
        start()
        compose.onNodeWithContentDescription("Add").assertIsDisplayed()
    }

    @Test
    fun backLeavesAnOpeningDocument() {
        showing = Showing.Opening("1")
        start()
        compose.onNodeWithText("Opening…").assertIsDisplayed()
        back()
        assertEquals(1, leaves)
    }

    @Test
    fun aDocumentIsShownAtItsPlace() {
        Document.open(fixture("mixed-sizes.pdf"), ScreenSize(80.0, 160.0)).use {
            place = Place(1, 30f)
            showing = Showing.Pages("1", it)
            start()
            compose.waitForIdle()
            assertNotNull(pagesView())
            assertTrue(pagesView()!!.width > 0)
            assertEquals(Place(1, 30f), place)
            showing = Showing.List
            compose.waitForIdle()
            assertNull(pagesView())
        }
    }

    @Test
    fun aTapOnThePageShowsTheMenuAndAnotherHidesIt() {
        read()
        assertFalse(isMenuShown())
        tapPages()
        assertTrue(isMenuShown())
        // At the side too, and no page is turned.
        tapPages(across = 0.99f)
        assertFalse(isMenuShown())
        assertEquals(0, place.page)
    }

    @Test
    fun backShowsTheMenuAndThenTheList() {
        read()
        openMenu()
        assertEquals(0, leaves)
        back()
        assertEquals(1, leaves)
    }

    @Test
    fun theMenuGoesToTheList() {
        read()
        openMenu()
        compose.onNodeWithContentDescription("Back to the list").performClick()
        assertEquals(1, leaves)
    }

    @Test
    fun theSystemBarsComeWithTheMenuAndThePagesStay() {
        read()
        val bars = { ViewCompat.getRootWindowInsets(compose.activity.window.decorView)!!.isVisible(Type.statusBars()) }
        val size = pagesView()!!.run { width to height }
        assertFalse(bars())
        openMenu()
        assertTrue(bars())
        assertEquals(size, pagesView()!!.run { width to height })
        tapPages()
        assertFalse(bars())
    }

    @Test
    fun aTapOnTheMenuItselfDoesNotHideIt() {
        read()
        openMenu()
        compose.onNodeWithText("A Title").performTouchInput { click() }
        compose.onNodeWithText("Page 1 of 4").performTouchInput { click() }
        compose.waitForIdle()
        assertTrue(isMenuShown())
        assertEquals(0, place.page)
    }

    @Test
    fun theSliderShowsThePageAndGoesThereWhenItIsLetGo() {
        read()
        openMenu()
        compose.onNodeWithText("Page 1 of 4").assertIsDisplayed()
        slider.performTouchInput {
            down(Offset(12f, centerY))
            moveTo(Offset(width / 2f, centerY))
            moveTo(Offset(width - 1f, centerY))
        }
        compose.onNodeWithText("Page 4 of 4").assertIsDisplayed()
        assertEquals(3f, sliderAt(), 0.1f)
        assertEquals(0, place.page)
        slider.performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(3, place.page)
        compose.onNodeWithText("Page 4 of 4").assertIsDisplayed()
    }

    @Test
    fun theReaderCanGoBackForAWhileAfterTheSlider() {
        read(at = 1)
        openMenu()
        slideTo(3f)
        // Trying another page doesn't lose the way back.
        slideTo(0f)
        assertEquals(0, place.page)
        compose.onNodeWithText("Back to page 2").performClick()
        compose.waitForIdle()
        assertEquals(1, place.page)
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
    }

    @Test
    fun theWayBackStaysWithoutTheMenuAndThenGoes() {
        read(at = 1)
        openMenu()
        slideTo(3f)
        tapPages()
        assertFalse(isMenuShown())
        compose.mainClock.advanceTimeBy(4000)
        compose.onNodeWithText("Back to page 2").assertIsDisplayed()
        compose.mainClock.advanceTimeBy(10_000)
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
        assertEquals(3, place.page)
    }

    @Test
    fun theWayBackAndTheMenuStayWhenTheDeviceIsTurned() {
        read(at = 1)
        openMenu()
        slideTo(3f)
        restored.emulateSavedInstanceStateRestore()
        assertTrue(isMenuShown())
        compose.onNodeWithText("Back to page 2").performClick()
        compose.waitForIdle()
        assertEquals(1, place.page)
    }

    @Test
    fun thereIsNoWayBackToThePageThatIsShown() {
        read(at = 1)
        openMenu()
        slideTo(3f)
        slideTo(1f)
        assertEquals(1, place.page)
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
    }

    @Test
    fun theWayBackStaysAsLongAfterEachUseOfTheSlider() {
        read(at = 1)
        openMenu()
        slideTo(3f)
        compose.mainClock.advanceTimeBy(4000)
        slideTo(2f)
        compose.mainClock.advanceTimeBy(4000)
        compose.onNodeWithText("Back to page 2").assertIsDisplayed()
    }

    @Test
    fun theSliderFollowsThePages() {
        read(at = 1)
        openMenu()
        slideTo(0f)
        assertEquals(0f, sliderAt())
        compose.runOnUiThread { pagesView()!!.goTo(Place(2, 0f)) }
        compose.waitForIdle()
        assertEquals(2f, sliderAt())
        compose.onNodeWithText("Page 3 of 4").assertIsDisplayed()
    }

    @Test
    fun theSamePageOffersNoWayBack() {
        read(at = 1)
        openMenu()
        slideTo(1.2f)
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
        assertEquals(1, place.page)
    }

    @Test
    fun theReaderChoosesBetweenTurningAndScrolling() {
        read(at = 2)
        openMenu()
        compose.onNodeWithText("Turn pages").assertIsSelected()
        compose.onNodeWithText("Scroll").performClick()
        compose.waitForIdle()
        assertFalse(reader.turning)
        compose.onNodeWithText("Scroll").assertIsSelected()
        assertEquals(2, place.page)
        // Every tap is for the menu now, also at the side.
        assertEquals(Tap.Menu, pagesView()!!.tapAt(1f, 300f))
    }

    @Test
    fun aDocumentOfOnePageHasNoSlider() {
        document = Document.open(fixture("outline-empty.pdf"), ScreenSize(80.0, 160.0))
        showing = Showing.Pages("1", document)
        start()
        compose.waitForIdle()
        back()
        compose.waitForIdle()
        compose.onNodeWithText("Untitled").assertIsDisplayed()
        compose.onNode(hasSetProgress()).assertDoesNotExist()
    }

    @Test
    fun theTapAreasAreShownUntilATap() {
        reader.hint = true
        read()
        compose.onNodeWithText("Previous page").assertIsDisplayed()
        compose.onNodeWithText("Menu").assertIsDisplayed()
        compose.onNodeWithText("Next page").assertIsDisplayed().performTouchInput { click() }
        compose.waitForIdle()
        assertFalse(reader.hint)
        compose.onNodeWithText("Next page").assertDoesNotExist()
        // That tap was only for the hint.
        assertEquals(0, place.page)
    }

    @Test
    fun theTapAreasWaitUntilTheMenuIsClosed() {
        reader.hint = true
        read()
        openMenu()
        compose.onNodeWithText("Next page").assertDoesNotExist()
        tapPages()
        compose.onNodeWithText("Next page").assertIsDisplayed()
    }

    @Test
    fun theShownTapAreasAreWhereTheTapsAre() {
        reader.hint = true
        read()
        val view = pagesView()!!
        val density = compose.density.density
        for ((text, tap) in listOf("Previous page" to Tap.Previous, "Next page" to Tap.Next)) {
            val area = compose.onNodeWithTag(text, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
            assertEquals(tap, view.tapAt(area.left + density, area.top + density))
            assertEquals(tap, view.tapAt(area.right - density, area.bottom - density))
            assertEquals(Tap.Menu, view.tapAt(area.center.x, area.top - density))
            val inwards = if (tap == Tap.Previous) area.right + density else area.left - density
            assertEquals(Tap.Menu, view.tapAt(inwards, area.center.y))
        }
    }
}
