package io.github.rikardg.noido

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyIsDefined
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import android.content.Intent
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.WindowInsets
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsCompat.Type
import androidx.core.view.WindowInsetsControllerCompat
import java.time.Duration
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowToast

private const val TABLET = "sw700dp-w1100dp-h700dp-land"
private const val PHONE_ON_ITS_SIDE = "sw360dp-w800dp-h360dp-land"

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ScreensTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()
    @Before
    fun setUp() = setUpBitmaps()

    private var showing: Showing by mutableStateOf(Showing.List)
    private var leaves = 0
    private var backs = 0
    private var place
        get() = reader.place
        set(to) {
            reader.place = to
            reader.read = to.page
        }

    private val reader = object : Reader {
        override var place = Place(0, 0f)
        override var read = 0
        override var ways by mutableStateOf(Ways(Way.Turn))
        override var hint by mutableStateOf(false)

        override fun hintSeen() {
            hint = false
        }

        override fun moved(place: Place, progress: Float, read: Int) {
            this.place = place
            this.read = read
        }

        override var zooms = Zooms()

        override fun zoomed(zooms: Zooms) {
            this.zooms = zooms
        }

        override fun choose(ways: Ways) {
            this.ways = ways
        }

        override fun leave() {
            leaves++
        }
    }

    private val restored by lazy { StateRestorationTester(compose) }

    /** What is shown once the app was closed and started again. */
    private var next: Showing? = null

    private fun start(entries: List<Entry> = emptyList()) = restored.setContent {
        val showing = remember { next } ?: showing
        App(showing, Listed(entries, failures = failures), Nothing, reader, news, onBack = { backs++ })
    }

    private lateinit var document: Document
    private var failures by mutableStateOf(emptyList<Failure>())
    private var news: NewVersion? by mutableStateOf(null)

    /** Shows a document, of four pages if no other is named. */
    private fun read(at: Int = 0, name: String = "comic.cbz") {
        document = Document.open(fixture(name), ScreenSize(80.0, 160.0))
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

        override fun remove(entries: List<Entry>) = Unit

        override fun keep(entry: Entry) = Unit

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
        assertEquals(1, backs)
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
        assertEquals(0, backs)
        back()
        assertEquals(1, backs)
    }

    @Test
    fun aDocumentThatWasLeftHasNoMenuWhenItIsShownAgain() {
        read()
        openMenu()
        back()
        // It may still be there for a while, and Android may save it like this.
        assertFalse(isMenuShown())
        compose.waitForIdle()
        back()
        assertEquals("there is nothing to go back to", 1, backs)
        assertTrue(isMenuShown())
    }

    @Test
    fun theMenuGoesToTheList() {
        read()
        openMenu()
        compose.onNodeWithContentDescription("Back to the list").performClick()
        assertEquals(1, leaves)
        assertEquals(0, backs)
    }

    private val bars get() = compose.activity.window.let { WindowCompat.getInsetsController(it, it.decorView) }

    @Test
    fun swipesFromTheEdgeAreLeftToAndroid() {
        read()
        assertEquals(WindowInsetsControllerCompat.BEHAVIOR_DEFAULT, bars.systemBarsBehavior)
    }

    @Test
    fun theMenuComesWithTheSystemBars() {
        read()
        assertFalse(isMenuShown())
        // As Android does for a swipe down from the top.
        compose.runOnUiThread { bars.show(Type.systemBars()) }
        compose.waitForIdle()
        assertTrue(isMenuShown())
        tapPages()
        assertFalse(isMenuShown())
    }

    /** Brings the bars, as from the top, or where Back isn't a gesture. */
    private fun swipeBarsIn(lifted: Boolean = false) {
        compose.onRoot().performTouchInput {
            down(Offset(width / 2f, 1f))
            moveBy(Offset(0f, height / 4f))
        }
        if (lifted) compose.onRoot().performTouchInput { up() }
        compose.runOnUiThread { bars.show(Type.systemBars()) }
        compose.waitForIdle()
        if (!lifted) compose.onRoot().performTouchInput { up() }
        compose.waitForIdle()
        assertTrue(isMenuShown())
    }

    /** The bars come while the finger is still down, and Back when it is lifted. */
    private fun swipeBack() {
        compose.onRoot().performTouchInput { down(Offset(1f, height / 2f)) }
        compose.runOnUiThread { bars.show(Type.systemBars()) }
        compose.waitForIdle()
        compose.onRoot().performTouchInput { cancel() }
        back()
        compose.waitForIdle()
    }

    @Test
    fun aSwipeBackThatBringsTheSystemBarsOnlyShowsTheMenu() {
        read()
        swipeBack()
        assertTrue(isMenuShown())
        assertEquals(0, backs)
        swipeBack()
        assertEquals(1, backs)
    }

    @Test
    fun aSwipeBackThatBringsTheSystemBarsReturnsFromALink() {
        read(at = 1)
        follow(3)
        swipeBack()
        assertEquals(1, place.page)
        assertFalse(isMenuShown())
        assertEquals(0, backs)
    }

    @Test
    fun backLeavesAfterTheMenuCameWithTheSystemBars() {
        read()
        compose.runOnUiThread { bars.show(Type.systemBars()) }
        compose.waitForIdle()
        swipeBack()
        assertEquals(1, backs)
    }

    /** The buttons of Android aren't in the window of noido. */
    @Test
    fun theBackButtonLeavesAfterASwipeForTheSystemBars() {
        read()
        swipeBarsIn()
        back()
        compose.waitForIdle()
        assertEquals(1, backs)
    }

    @Test
    fun theBackButtonLeavesIfTheSystemBarsCameAfterTheFingerWasLifted() {
        read()
        swipeBarsIn(lifted = true)
        back()
        compose.waitForIdle()
        assertEquals(1, backs)
    }

    @Test
    fun theBackButtonReturnsFromALinkAfterASwipeForTheSystemBars() {
        read(at = 1)
        follow(3)
        swipeBarsIn()
        back()
        compose.waitForIdle()
        assertEquals(1, place.page)
        assertFalse(isMenuShown())
        assertEquals(0, backs)
    }

    /** On an older Android the first swipe only brings the bars. */
    @Test
    fun theSecondSwipeReturnsFromALinkWhereTheFirstOnlyBringsTheSystemBars() {
        read(at = 1)
        follow(3)
        swipeBarsIn()
        swipeBack()
        assertEquals(1, place.page)
        assertFalse(isMenuShown())
        assertEquals(0, backs)
    }

    @Test
    fun backLeavesFromAMenuThatTheReaderOpenedAfterALink() {
        read(at = 1)
        follow(3)
        swipeBarsIn()
        tapPages()
        assertFalse(isMenuShown())
        tapPages()
        assertTrue(isMenuShown())
        back()
        compose.waitForIdle()
        assertEquals(1, backs)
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

    private fun dragTo(vararg parts: Float) {
        slider.performTouchInput {
            down(Offset(12f, centerY))
            for (part in parts) moveTo(Offset(part * (width - 1), centerY))
        }
        compose.waitForIdle()
    }

    @Test
    fun thePagesFollowTheSlider() {
        read()
        openMenu()
        dragTo(0.5f, 1f)
        assertEquals(3, pagesView()!!.place!!.page)
        assertEquals("the reader has not gone there yet", 0, place.page)
        slider.performTouchInput { moveTo(Offset(width * 0.66f, centerY)) }
        compose.waitForIdle()
        assertEquals(2, pagesView()!!.place!!.page)
        slider.performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(2, place.page)
        compose.onNodeWithText("Back to page 1").performClick()
        compose.waitForIdle()
        assertEquals(0, place.page)
        // Moves count again. The first tap closes the menu.
        tapPages()
        tapPages(across = 0.9f)
        assertEquals(1, place.page)
    }

    @Test
    fun theSliderBackWhereItStartedLeavesTheReaderAtTheSamePlace() {
        reader.ways = Ways(Way.Scroll)
        read(name = "mixed-sizes.pdf")
        compose.runOnUiThread { pagesView()!!.goTo(Place(0, 30f)) }
        val before = place
        assertTrue("$before", before.y > 0)
        openMenu()
        dragTo(0.5f, 1f, 0f)
        assertEquals(before, pagesView()!!.place)
        slider.performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(before, place)
        compose.onNodeWithText("Back to page 1").assertDoesNotExist()
        compose.runOnUiThread { pagesView()!!.goTo(Place(1, 0f)) }
        assertEquals(1, place.page)
    }

    @Test
    fun theReaderStaysOnThePageIfTheMenuGoesDuringTheDrag() {
        read()
        openMenu()
        dragTo(0.5f, 1f)
        compose.runOnUiThread { pagesView()!!.onMenu() }
        compose.waitForIdle()
        assertFalse(isMenuShown())
        assertEquals(3, place.page)
        compose.onNodeWithText("Back to page 1").assertIsDisplayed()
        tapPages(across = 0.1f)
        assertEquals(2, place.page)
    }

    @Test
    fun turningTheDeviceDuringADragLeavesTheReaderWhereTheyWere() {
        read(at = 1)
        openMenu()
        dragTo(0.5f, 1f)
        restored.emulateSavedInstanceStateRestore()
        assertEquals(1, place.page)
        assertEquals(1, pagesView()!!.place!!.page)
    }

    @Test
    fun leavingDuringADragKeepsThePlaceWhereItStarted() {
        read(at = 1)
        openMenu()
        dragTo(0.5f, 1f)
        showing = Showing.List
        compose.waitForIdle()
        assertEquals(1, place.page)
    }

    @Test
    fun theSliderBackWhereItStartedUndoesWhatAnotherFingerDid() {
        read()
        openMenu()
        dragTo(0.5f, 1f)
        compose.runOnUiThread { pagesView()!!.goTo(Place(0, 0f)) }
        slider.performTouchInput { moveTo(Offset(0f, centerY)) }
        compose.runOnUiThread { pagesView()!!.goTo(Place(2, 0f)) }
        slider.performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(0, place.page)
        assertEquals(0, pagesView()!!.place!!.page)
    }

    @Test
    fun aZoomedPageIsMovedAsFarSidewaysAfterTheSlider() {
        read()
        zoomIn()
        compose.runOnUiThread { pagesView()!!.goTo(Place(0, 0f), across = 0.4f) }
        openMenu()
        dragTo(0.5f, 1f, 0f)
        assertEquals(0, pagesView()!!.place!!.page)
        assertEquals(0.4f, pagesView()!!.across, 0.01f)
        slider.performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(0.4f, pagesView()!!.across, 0.01f)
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
        assertEquals(Ways(Way.Scroll), reader.ways)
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
    fun theTapAreasAreNotShownWhenThePagesAreScrolled() {
        reader.hint = true
        reader.ways = Ways(Way.Scroll)
        read()
        compose.onNodeWithText("Next page").assertDoesNotExist()
        reader.ways = Ways(Way.Turn)
        compose.waitForIdle()
        compose.onNodeWithText("Next page").assertIsDisplayed()
    }

    @Test
    fun anUprightScreenHasNoChoiceOfTwoPages() {
        read()
        openMenu()
        compose.onNodeWithText("Two pages").assertDoesNotExist()
        compose.onNodeWithText("First page alone").assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = TABLET)
    fun aTabletOnItsSideShowsTwoPagesUntilTheReaderChooses() {
        reader.hint = true
        reader.ways = Ways(Way.Scroll)
        read(at = 1)
        compose.onNodeWithText("Next page").assertIsDisplayed().performTouchInput { click() }
        openMenu()
        compose.onNodeWithText("Two pages").assertIsSelected()
        compose.onNodeWithText("Pages 2–3 of 4").assertIsDisplayed()
        compose.onNodeWithText("First page alone").assertIsOn().performClick()
        compose.waitForIdle()
        compose.onNodeWithText("First page alone").assertIsOff()
        compose.onNodeWithText("Pages 1–2 of 4").assertIsDisplayed()
        compose.onNodeWithText("Scroll").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("First page alone").assertDoesNotExist()
        assertEquals(Ways(Way.Scroll, Way.Scroll, firstAlone = false), reader.ways)
        assertEquals(Tap.Menu, pagesView()!!.tapAt(1f, 300f))
    }

    @Test
    @Config(qualifiers = PHONE_ON_ITS_SIDE)
    fun aPhoneOnItsSideShowsTwoPagesOnceTheReaderChoosesThem() {
        read()
        openMenu()
        compose.onNodeWithText("Turn pages").assertIsSelected()
        compose.onNodeWithText("Page 1 of 4").assertIsDisplayed()
        compose.onNodeWithText("Two pages").performClick()
        compose.waitForIdle()
        assertEquals(Ways(Way.Turn, Way.TwoPages), reader.ways)
        compose.onNodeWithText("First page alone").assertIsDisplayed().assertIsOn()
        slideTo(3f)
        assertEquals(3, place.page)
        compose.onNodeWithText("Page 4 of 4").assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = TABLET)
    fun theOtherPageOfAPairOffersNoWayBack() {
        read(at = 1)
        openMenu()
        slideTo(2f)
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
        compose.onNodeWithText("Pages 2–3 of 4").assertIsDisplayed()
        slideTo(3f)
        compose.onNodeWithText("Back to page 2").assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = TABLET)
    fun linksAndBackKeepToPairs() {
        read(name = "outline.pdf")
        val pages = document.pages.size
        assertTrue("$pages", pages >= 5)
        // The view has had its functions since before this.
        compose.runOnUiThread { reader.choose(reader.ways.copy(firstAlone = false)) }
        compose.waitForIdle()
        fun follow(page: Int) {
            compose.runOnUiThread { pagesView()!!.onFollow(Goes.To(Place(page, 0f))) }
            compose.waitForIdle()
        }
        follow(1)
        compose.onNodeWithText("Back to page 1").assertDoesNotExist()
        follow(2)
        assertEquals(2, place.page)
        // These two were a pair when the view got its functions.
        compose.onNodeWithText("Back to page 2").assertIsDisplayed()
        // The other page of the pair counts now, as after a drag.
        place = Place(3, 0f)
        back()
        compose.waitForIdle()
        assertEquals(1, place.page)
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = TABLET)
    fun thePairWithThePageThatIsReadIsShown() {
        place = Place(0, 0f)
        document = Document.open(fixture("comic.cbz"), ScreenSize(80.0, 160.0))
        reader.place = Place(0, document.pages[0].height * 0.9f)
        reader.read = 1
        showing = Showing.Pages("1", document)
        start(listOf(Entry("1", "A Title", 1, 1)))
        compose.waitForIdle()
        assertEquals(Place(1, 0f), place)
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

    private fun follow(page: Int, y: Float = 0f) = follow(Goes.To(Place(page, y)))

    private fun follow(goes: Goes) {
        compose.runOnUiThread { pagesView()!!.onFollow(goes) }
        compose.waitForIdle()
    }

    private fun turnTo(page: Int) {
        compose.runOnUiThread { pagesView()!!.goTo(Place(page, 0f)) }
        compose.waitForIdle()
    }

    /** The first link of links.pdf, in the middle of its line. */
    private fun tapFirstLink(page: PageSize) = compose.runOnUiThread {
        val view = pagesView()!!
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(200))
        val scale = minOf(view.width / page.width, view.height / page.height)
        val x = (view.width - page.width * scale) / 2 + 122 * scale
        val y = (view.height - page.height * scale) / 2 + 92 * scale
        val down = SystemClock.uptimeMillis()
        for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
            val event = MotionEvent.obtain(down, down, action, x, y, 0)
            view.dispatchTouchEvent(event)
            event.recycle()
        }
    }

    @Test
    fun aTapFollowsALinkAndBackReturns() {
        read(name = "links.pdf")
        val page = document.pages[0]
        // The links come from another thread. Until then, such a tap would
        // turn to the page before, and there is none.
        compose.waitUntil(30_000) {
            tapFirstLink(page)
            place.page == 1
        }
        assertTrue("room above the place", place.y < 192f)
        back()
        assertEquals(Place(0, 0f), place)
        assertFalse(isMenuShown())
        back()
        compose.waitForIdle()
        assertTrue(isMenuShown())
    }

    @Test
    fun backGoesThroughAllTheLinksThatWereFollowed() {
        read(at = 1)
        follow(3)
        follow(0)
        back()
        assertEquals(3, place.page)
        back()
        assertEquals(1, place.page)
        assertEquals(0, backs)
        assertFalse(isMenuShown())
    }

    @Test
    fun backPassesOverAPlaceThatIsOnTheScreen() {
        read(at = 1)
        follow(3)
        follow(0)
        // The reader went back some other way.
        turnTo(3)
        back()
        assertEquals(1, place.page)
        follow(2)
        turnTo(1)
        back()
        compose.waitForIdle()
        assertTrue("nothing is left to return to", isMenuShown())
        assertEquals(1, place.page)
    }

    @Test
    fun aLinkToWhereTheReaderIsLeavesNothingToReturnTo() {
        read(at = 1)
        follow(1, 50f)
        turnTo(2)
        openMenu()
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
    }

    @Test
    fun aLinkOffersTheWayBackToo() {
        read(at = 1)
        follow(3)
        compose.onNodeWithText("Back to page 2").performClick()
        compose.waitForIdle()
        assertEquals(1, place.page)
        turnTo(2)
        openMenu()
    }

    @Test
    fun theWayBackIsToTheLastLink() {
        read(at = 1)
        follow(3)
        follow(0)
        compose.onNodeWithText("Back to page 4").performClick()
        compose.waitForIdle()
        assertEquals(3, place.page)
        back()
        assertEquals(1, place.page)
    }

    @Test
    fun backAfterReadingOnOffersThePlaceThatWasLeft() {
        read(at = 0)
        follow(1)
        turnTo(3)
        back()
        compose.waitForIdle()
        assertEquals("where the link went", 1, place.page)
        back()
        compose.waitForIdle()
        assertEquals("where it was followed", 0, place.page)
        compose.onNodeWithText("Back to page 4").performClick()
        compose.waitForIdle()
        assertEquals(3, place.page)
    }

    @Test
    fun backDoesNotGoOnToWhereALinkWentFromWhereItWasFollowed() {
        read(at = 1)
        follow(3)
        turnTo(1)
        openMenu()
        assertEquals(1, place.page)
    }

    @Test
    fun whereALinkWentIsKeptWhenTheDeviceIsTurned() {
        read(at = 0)
        follow(1)
        turnTo(3)
        restored.emulateSavedInstanceStateRestore()
        back()
        assertEquals(1, place.page)
        back()
        assertEquals(0, place.page)
    }

    @Test
    fun backFromANoteOffersNothing() {
        read(at = 1)
        follow(3)
        back()
        compose.waitForIdle()
        assertEquals(1, place.page)
        compose.onNodeWithText("Back to page 4").assertDoesNotExist()
        compose.onNodeWithText("Back to page 2").assertDoesNotExist()
    }

    @Test
    fun linksThatWereFollowedAreKeptWhenTheDeviceIsTurned() {
        read(at = 1)
        follow(3)
        follow(0)
        restored.emulateSavedInstanceStateRestore()
        back()
        back()
        assertEquals(1, place.page)
    }

    @Test
    fun linksThatWereFollowedAreKeptWhenAndroidClosesTheApp() {
        read(at = 1)
        follow(3)
        Document.open(fixture("comic.cbz"), ScreenSize(80.0, 160.0)).use { again ->
            // The app has to open it again, which gives another one.
            compose.runOnUiThread { next = Showing.Pages("1", again) }
            restored.emulateSavedInstanceStateRestore()
            compose.waitForIdle()
            back()
            compose.waitForIdle()
            assertEquals(1, place.page)
            showing = Showing.List
            compose.waitForIdle()
        }
    }

    @Test
    fun backReturnsToTheSidewaysPlaceOfAZoomedPage() {
        read(at = 1)
        val view = pagesView()!!
        compose.runOnUiThread { view.goTo(Place(1, 0f)) }
        zoomIn()
        val across = view.across
        assertTrue("$across", across > 0.3f)
        follow(3)
        assertEquals(0f, view.across, 0.01f)
        back()
        assertEquals(across, view.across, 0.01f)
        follow(3)
        compose.onNodeWithText("Back to page 2").performClick()
        compose.waitForIdle()
        assertEquals(across, view.across, 0.01f)
    }

    /** A double tap to the right of the middle. */
    private fun zoomIn() = compose.runOnUiThread {
        val view = pagesView()!!
        repeat(2) {
            val down = SystemClock.uptimeMillis()
            for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
                val event = MotionEvent.obtain(down, down, action, view.width * 0.7f, view.height / 2f, 0)
                view.dispatchTouchEvent(event)
                event.recycle()
            }
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(100))
        }
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
    }

    @Test
    fun anAddressIsOpenedInAnotherApp() {
        read(at = 1)
        follow(Goes.Web("HTTPS://example.org/a"))
        val opened = shadowOf(compose.activity).nextStartedActivity
        assertEquals(Intent.ACTION_VIEW, opened.action)
        assertEquals("https://example.org/a", opened.dataString)
        follow(Goes.Web("mailto:a@example.org"))
        val mail = shadowOf(compose.activity).nextStartedActivity
        assertEquals(Intent.ACTION_SENDTO, mail.action)
        assertEquals("mailto:a@example.org", mail.dataString)
        openMenu()
    }

    @Test
    fun anAddressThatNoAppOpensIsNamed() {
        shadowOf(compose.activity.application).checkActivities(true)
        read()
        follow(Goes.Web("https://example.org/a"))
        assertEquals("No app on this device opens https://example.org/a", ShadowToast.getTextOfLatestToast())
        follow(Goes.Web("https://example.org/" + "a".repeat(2000)))
        assertTrue(ShadowToast.getTextOfLatestToast().length < 200)
    }

    private fun shows(text: String) = compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun describes(text: String) =
        compose.onAllNodesWithContentDescription(text).fetchSemanticsNodes().isNotEmpty()

    /** Opens the menu and then the outline. */
    private fun openOutline() {
        // Back would return from a heading first.
        tapPages()
        assertTrue(isMenuShown())
        compose.waitUntil(30_000) { describes("Contents") }
        compose.onNodeWithContentDescription("Contents").performClick()
        compose.waitUntil(30_000) { describes("Close") }
    }

    private fun scrollTo(heading: String) =
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(heading))

    @Test
    fun aHeadingLeadsToItsPlaceAndClosesTheMenu() {
        read(at = 4, name = "outline.pdf")
        openOutline()
        compose.onNodeWithText("Åsa").assertIsSelected()
        scrollTo("Section 1.1")
        compose.onNodeWithText("Section 1.1").performClick()
        compose.waitForIdle()
        assertEquals(1, place.page)
        assertTrue("room above the heading", place.y > 0 && place.y < 192)
        assertFalse(describes("Close"))
        assertFalse(isMenuShown())
        compose.onNodeWithText("Back to page 5").assertIsDisplayed()
        openOutline()
        compose.onNodeWithText("Section 1.1").assertIsSelected()
    }

    private fun goToHeading(heading: String) {
        openOutline()
        scrollTo(heading)
        compose.onNodeWithText(heading).performClick()
        compose.waitForIdle()
    }

    @Test
    fun backReturnsFromAHeading() {
        read(at = 4, name = "outline.pdf")
        goToHeading("Section 1.1")
        assertEquals(1, place.page)
        back()
        compose.waitForIdle()
        assertEquals(4, place.page)
        assertFalse(isMenuShown())
        // There is nothing more to return to.
        openMenu()
        assertEquals(0, backs)
    }

    @Test
    fun backAfterReadingOnGoesToTheHeadingFirst() {
        read(at = 4, name = "outline.pdf")
        goToHeading("Section 1.1")
        val heading = place
        turnTo(2)
        back()
        assertEquals(heading, place)
        turnTo(3)
        back()
        assertEquals("once more", heading, place)
        back()
        assertEquals(4, place.page)
        openMenu()
        assertEquals(0, backs)
    }

    private fun pressBackTo(page: Int) {
        compose.onNodeWithText("Back to page $page").performClick()
        compose.waitForIdle()
    }

    @Test
    fun theWayBackToBeforeTheSliderUndoesTheHeadingToo() {
        read(at = 4, name = "outline.pdf")
        openMenu()
        slideTo(3f)
        tapPages()
        goToHeading("Section 1.1")
        pressBackTo(5)
        assertEquals(4, place.page)
        openMenu()
        assertEquals(4, place.page)
    }

    @Test
    fun theWayBackAfterReadingOnUndoesOnlyWhatCameLater() {
        read(at = 4, name = "outline.pdf")
        goToHeading("Section 1.1")
        val heading = place
        turnTo(3)
        back()
        assertEquals(heading, place)
        goToHeading("Chapter 1")
        pressBackTo(4)
        assertEquals(3, place.page)
        back()
        assertEquals(heading, place)
        back()
        assertEquals(4, place.page)
        openMenu()
    }

    @Test
    fun theWayBackUndoesAHeadingChosenAfterBack() {
        read(at = 4, name = "outline.pdf")
        goToHeading("Section 1.1")
        turnTo(3)
        back()
        back()
        assertEquals(4, place.page)
        goToHeading("Chapter 1")
        pressBackTo(4)
        assertEquals(3, place.page)
        openMenu()
        assertEquals(3, place.page)
    }

    @Test
    fun aHeadingOnTheScreenLeavesNothingToReturnTo() {
        read(at = 1, name = "outline.pdf")
        goToHeading("Section 1.1")
        turnTo(3)
        openMenu()
        assertEquals(3, place.page)
    }

    @Test
    fun aPageIsNotOfferedFromItself() {
        read(at = 4, name = "outline.pdf")
        zoomIn()
        val start = Place(4, 100f)
        compose.runOnUiThread { pagesView()!!.goTo(start) }
        follow(1)
        follow(2)
        turnTo(4)
        back()
        back()
        back()
        assertEquals(start.page, place.page)
        assertEquals(start.y, place.y, 0.1f)
        compose.waitForIdle()
        compose.onNodeWithText("Back to page 5").assertDoesNotExist()
    }

    @Test
    fun backGoesToAHeadingAsTheJumpDid() {
        reader.ways = Ways(Way.Scroll)
        read(at = 4, name = "outline.pdf")
        zoomIn()
        goToHeading("Section 1.1")
        val heading = place
        compose.runOnUiThread { pagesView()!!.goTo(Place(3, 0f), across = 0.8f) }
        compose.waitForIdle()
        back()
        assertEquals(heading, place)
        assertEquals(0f, pagesView()!!.across, 0.01f)
        back()
        assertEquals(4, place.page)
    }

    /** The places were kept in another way before. */
    @Test
    fun linksOfAnotherVersionOfTheAppAreForgotten() {
        val link = listOf<Any>(3, 20f, 0.5f, 1)
        for (count in 1..10) assertEquals(emptyList<Followed>(), followedOf(List(count) { link }.flatten()))
        assertEquals(
            listOf(Followed(Place(3, 20f), 0.5f, Place(1, 4f))),
            followedOf(listOf(3, 20f, 0.5f, 1, 4f)),
        )
    }

    @Test
    fun backGoesThroughAllTheHeadings() {
        read(at = 4, name = "outline.pdf")
        goToHeading("Section 1.1")
        val first = place
        goToHeading("Chapter 1")
        assertNotEquals(first, place)
        back()
        assertEquals(first, place)
        back()
        assertEquals(4, place.page)
    }

    @Test
    fun theWayBackToTheStartLeavesNoHeadingToReturnTo() {
        read(at = 4, name = "outline.pdf")
        goToHeading("Section 1.1")
        goToHeading("Chapter 1")
        compose.onNodeWithText("Back to page 5").performClick()
        compose.waitForIdle()
        assertEquals(4, place.page)
        turnTo(3)
        openMenu()
        assertEquals(3, place.page)
    }

    @Test
    fun backDoesNotReturnFromTheSlider() {
        read()
        openMenu()
        slideTo(2f)
        tapPages()
        assertFalse(isMenuShown())
        openMenu()
        assertEquals(2, place.page)
    }

    @Test
    fun backClosesOnlyTheOutline() {
        read(name = "outline.pdf")
        openOutline()
        back()
        compose.waitForIdle()
        assertFalse(describes("Close"))
        assertTrue(isMenuShown())
        assertEquals(0, backs)
        back()
        assertEquals(1, backs)
    }

    @Test
    fun theOutlineStaysWhenTheDeviceIsTurned() {
        read(name = "outline.pdf")
        openOutline()
        // The document has it folded.
        compose.onNodeWithContentDescription("Unfold Chapter 2").performClick()
        compose.onNodeWithText("Hidden").assertIsDisplayed()
        restored.emulateSavedInstanceStateRestore()
        compose.waitUntil(30_000) { shows("Hidden") }
    }

    @Test
    fun aHeadingWithAnAddressLeavesTheOutlineOpen() {
        read(name = "outline.pdf")
        openOutline()
        compose.onNodeWithText("Chapter 2").performClick()
        compose.waitForIdle()
        assertEquals("https://example.org/", shadowOf(compose.activity).nextStartedActivity.dataString)
        assertTrue(describes("Close"))
    }

    @Test
    fun aDocumentWithoutAnOutlineHasNoButtonForIt() {
        read()
        openMenu()
        // As long as it takes at most elsewhere.
        Thread.sleep(500)
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Contents").assertDoesNotExist()
    }

    @Test
    fun aSecondTapWhileTheOutlineGoesAwayGoesNowhere() {
        read(name = "outline.pdf")
        openOutline()
        scrollTo("Chapter 1")
        compose.mainClock.autoAdvance = false
        for (title in listOf("Section 1.1", "Deep")) {
            compose.onNodeWithText(title).performSemanticsAction(SemanticsActions.OnClick) { assertTrue(it()) }
        }
        compose.mainClock.autoAdvance = true
        compose.waitForIdle()
        assertEquals(1, place.page)
    }

    @Test
    fun aNewVersionIsOffered() {
        val done = mutableListOf<String>()
        read()
        news = object : NewVersion {
            override fun open() { done += "open" }

            override fun passOver() { done += "pass over" }
        }
        compose.onNodeWithText("The file has changed since you added it").assertIsDisplayed()
        // TalkBack says it when it comes.
        compose.onNode(keyIsDefined(SemanticsProperties.LiveRegion)).assertExists()
        compose.onNodeWithText("Open the new version").performClick()
        openMenu()
        compose.onNodeWithText("Keep this one").performClick()
        assertEquals(listOf("open", "pass over"), done)
        assertEquals("the page didn't get the taps", 0, place.page)
    }

    @Test
    fun aNewVersionThatCannotBeOpenedIsSaidOverThePages() {
        read()
        failures = listOf(Failure("a.pdf", "no pages"))
        compose.onNodeWithText("a.pdf can’t be opened: no pages").assertIsDisplayed()
        assertNotNull(pagesView())
    }

    @Test
    fun anotherVersionOfTheDocumentIsDrawnAnew() {
        read(at = 1)
        openMenu()
        val before = pagesView()
        Document.open(fixture("outline.pdf"), ScreenSize(80.0, 160.0)).use { new ->
            showing = Showing.Pages("1", new)
            compose.waitForIdle()
            assertTrue(pagesView() != before)
            openMenu()
            compose.onNodeWithText("Page 2 of 5").assertIsDisplayed()
            compose.waitUntil(30_000) { describes("Contents") }
            showing = Showing.List
            compose.waitForIdle()
        }
    }

    @Test
    fun theZoomIsRememberedForTheDocument() {
        reader.zooms = Zooms(upright = 2f)
        read()
        assertEquals(2f, pagesView()!!.zoom, 0f)
        pagesView()!!.onZoomed(Zooms(upright = 3f))
        assertEquals(Zooms(upright = 3f), reader.zooms)
    }

    @Test
    fun pagesAreAsFarFromBothSidesAsTheCameraNeeds() {
        document = Document.open(fixture("comic.cbz"), ScreenSize(80.0, 160.0))
        var camera by mutableStateOf(Insets.of(40, 0, 0, 0))
        compose.setContent {
            val insets = WindowInsetsCompat.Builder().setInsets(Type.displayCutout(), camera).build()
            DeviceConfigurationOverride(DeviceConfigurationOverride.WindowInsets(insets)) {
                App(Showing.Pages("1", document), Listed(emptyList()), Nothing, reader)
            }
        }
        compose.waitForIdle()
        assertEquals(40, pagesView()!!.side)
        camera = Insets.of(0, 0, 60, 0)
        compose.waitForIdle()
        assertEquals(60, pagesView()!!.side)
        camera = Insets.of(0, 80, 0, 0)
        compose.waitForIdle()
        assertEquals(0, pagesView()!!.side)
    }
}
