package io.github.rikardg.noido

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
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

    private var showing: Showing by mutableStateOf(Showing.List)
    private var leaves = 0
    private var place = Place(0, 0f)

    private fun start() = compose.setContent {
        App(showing, Listed(emptyList()), Nothing, { place }, { moved, _ -> place = moved }, { leaves++ })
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
    fun aDocumentIsShownAtItsPlaceAndBackLeavesIt() {
        Document.open(fixture("mixed-sizes.pdf"), ScreenSize(80.0, 160.0)).use {
            place = Place(1, 30f)
            showing = Showing.Pages("1", it)
            start()
            compose.waitForIdle()
            assertNotNull(pagesView())
            assertTrue(pagesView()!!.width > 0)
            assertEquals(Place(1, 30f), place)
            back()
            assertEquals(1, leaves)
            showing = Showing.List
            compose.waitForIdle()
            assertNull(pagesView())
        }
    }
}
