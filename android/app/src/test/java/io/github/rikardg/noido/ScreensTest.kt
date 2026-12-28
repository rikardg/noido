package io.github.rikardg.noido

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ScreensTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()
    @Before
    fun setUp() = setUpBitmaps()

    private var showing: Showing by mutableStateOf(Showing.Nothing)
    private var opens = 0
    private var leaves = 0
    private var place = Place(0, 0f)

    private fun start() = compose.setContent {
        App(showing, place, { place = it }, { opens++ }, { leaves++ })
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

    @Test
    fun theFirstScreenOpensADocument() {
        start()
        compose.onNodeWithText("Open a document").performClick()
        assertEquals(1, opens)
    }

    @Test
    fun aFileThatFailedIsNamedWithTheReason() {
        showing = Showing.Failed("tax.pdf", "no pages")
        start()
        compose.onNodeWithText("tax.pdf can’t be opened: no pages").assertIsDisplayed()
        compose.onNodeWithText("Open a document").assertIsDisplayed()
        showing = Showing.Failed(null, "no pages")
        compose.onNodeWithText("The file can’t be opened: no pages").assertIsDisplayed()
    }

    @Test
    fun backLeavesAnOpeningDocument() {
        showing = Showing.Opening
        start()
        compose.onNodeWithText("Opening…").assertIsDisplayed()
        back()
        assertEquals(1, leaves)
    }

    @Test
    fun aDocumentIsShownAtItsPlaceAndBackLeavesIt() {
        Document.open(fixture("mixed-sizes.pdf"), ScreenSize(80.0, 160.0)).use {
            place = Place(1, 30f)
            showing = Showing.Pages(it)
            start()
            compose.waitForIdle()
            assertNotNull(pagesView())
            assertTrue(pagesView()!!.width > 0)
            assertEquals(Place(1, 30f), place)
            back()
            assertEquals(1, leaves)
            showing = Showing.Nothing
            compose.waitForIdle()
            assertNull(pagesView())
        }
    }
}
