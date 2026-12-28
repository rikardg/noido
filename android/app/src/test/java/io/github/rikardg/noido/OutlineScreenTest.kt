package io.github.rikardg.noido

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyNotDefined
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class OutlineScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()
    private val restored by lazy { StateRestorationTester(compose) }
    private val gone = mutableListOf<Goes>()
    private var closed = 0

    private fun to(page: Int) = Goes.To(Place(page, 0f))

    private val few = listOf(
        Heading(0, "One", false, to(0)),
        Heading(1, "One A", false, to(1)),
        Heading(0, "Part", false, null),
        Heading(1, "Two", false, to(5)),
        Heading(0, "Nowhere", false, null),
        Heading(0, "", false, to(6)),
    )

    private fun show(headings: List<Heading>, at: Place = Place(0, 0f)) = restored.setContent {
        OutlineScreen(headings, at, 0f, { gone += it }) { closed++ }
    }

    @Test
    fun aHeadingHasItsPageAndGoesThere() {
        show(few)
        compose.onNodeWithText("Contents").assertIsDisplayed()
        compose.onNodeWithText("One").performClick()
        compose.onNodeWithText("Untitled").performClick()
        assertEquals(listOf<Goes>(to(0), to(6)), gone)
        compose.onNodeWithText("7", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun aHeadingIsUnfoldedAndFolded() {
        show(few)
        compose.onNodeWithText("One A").assertDoesNotExist()
        compose.onNodeWithContentDescription("Unfold One").performClick()
        compose.onNodeWithText("One A").assertIsDisplayed()
        restored.emulateSavedInstanceStateRestore()
        compose.onNodeWithText("One A").assertIsDisplayed()
        compose.onNodeWithContentDescription("Fold One").performClick()
        compose.onNodeWithText("One A").assertDoesNotExist()
        assertEquals(emptyList<Goes>(), gone)
    }

    @Test
    fun aHeadingThatGoesNowhereIsUnfoldedByATap() {
        show(few)
        compose.onNodeWithText("Part").performClick()
        compose.onNodeWithText("Two").assertIsDisplayed()
        compose.onNodeWithText("Nowhere").assertIsNotEnabled()
        assertEquals(emptyList<Goes>(), gone)
    }

    @Test
    fun itOpensWhereTheReaderIs() {
        val many = (0 until 300).map { Heading(it % 2, "Heading $it", false, to(it)) }
        show(many, Place(201, 0f))
        // TalkBack would say "not selected" for each of the others.
        compose.onNodeWithText("Heading 201").assertIsDisplayed().assertIsSelected()
        compose.onNodeWithText("Heading 200").assert(keyNotDefined(SemanticsProperties.Selected))
    }

    @Test
    fun aLongTitleAtAGreatDepthStaysOnTheScreen() {
        show((0 until 70).map { Heading(it, "Deep $it ${"word ".repeat(40)}", true, to(0)) }, Place(0, 0f))
        val title = compose.onNodeWithText("Deep 69", substring = true, useUnmergedTree = true)
        title.assertIsDisplayed()
        val screen = compose.onRoot().fetchSemanticsNode().size.width
        assertTrue(title.fetchSemanticsNode().size.width > screen / 3)
    }

    @Test
    fun itCanBeClosed() {
        show(few)
        compose.onNodeWithContentDescription("Close").performClick()
        assertEquals(1, closed)
    }
}
