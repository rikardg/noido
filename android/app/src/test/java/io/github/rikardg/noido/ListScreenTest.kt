package io.github.rikardg.noido

import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.WindowInsets
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyIsDefined
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTouchInput
import androidx.core.graphics.Insets
import androidx.core.view.WindowInsetsCompat
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ListScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var listed by mutableStateOf(Listed(null))
    private val done = mutableListOf<String>()

    private val actions = object : ListActions {
        override fun add() { done += "add" }

        override fun stop(file: Adding) { done += "stop ${file.name}" }

        override fun open(entry: Entry) { done += "open ${entry.id}" }

        override fun remove(entries: List<Entry>) { done += entries.map { "remove ${it.id}" } }

        override fun keep(entry: Entry) { done += "keep ${entry.id}" }

        override fun forgetFailures() { done += "seen" }

        override fun cover(id: String): Bitmap? = null
    }

    private fun show(shown: Listed) {
        listed = shown
        compose.setContent {
            MaterialTheme {
                ListScreen(listed, actions)
                if (listed.failures.isNotEmpty()) Failures(listed.failures, actions::forgetFailures)
            }
        }
    }

    private val two = listOf(Entry("7", "A Novel", 1_000_000, 2), Entry("8", "", 5, 1))

    @Test
    fun anEmptyListSaysWhatNoidoOpens() {
        show(Listed(emptyList()))
        compose.onNodeWithText("noido opens PDF", substring = true).assertIsDisplayed()
        compose.onNodeWithContentDescription("Add").performClick()
        assertEquals(listOf("add"), done)
    }

    @Test
    fun aListThatIsNotReadYetDoesNotLookEmpty() {
        show(Listed(null))
        compose.onNodeWithText("noido opens PDF", substring = true).assertDoesNotExist()
    }

    @Test
    fun aDocumentIsOpenedWithATap() {
        show(Listed(two))
        compose.onNodeWithText("A Novel").assertIsDisplayed()
        compose.onNodeWithText("MB", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Untitled").performClick()
        assertEquals(listOf("open 8"), done)
    }

    @Test
    fun aDocumentIsRemovedAfterAQuestion() {
        show(Listed(two))
        compose.onNodeWithContentDescription("More for A Novel").performClick()
        compose.onNodeWithText("Remove").performClick()
        compose.onNodeWithText("Remove A Novel?").assertIsDisplayed()
        assertEquals(emptyList<String>(), done)
        compose.onNodeWithText("Remove").performClick()
        assertEquals(listOf("remove 7"), done)
        compose.onNodeWithText("Remove A Novel?").assertDoesNotExist()
    }

    @Test
    fun cancellingRemovesNothing() {
        show(Listed(two))
        compose.onNodeWithText("A Novel").performTouchInput { longClick() }
        compose.onNodeWithText("Remove").performClick()
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Remove A Novel?").assertDoesNotExist()
        assertEquals(emptyList<String>(), done)
    }

    @Test
    fun aFileThatIsAddedCanBeStopped() {
        show(Listed(emptyList(), listOf(Adding().apply { name = "big.pdf" })))
        compose.onNodeWithText("big.pdf").assertIsDisplayed()
        compose.onNodeWithText("Adding…").assertIsDisplayed()
        compose.onNodeWithText("Stop").performClick()
        assertEquals(listOf("stop big.pdf"), done)
    }

    @Test
    fun filesThatFailedAreNamedWithTheReason() {
        show(Listed(two, failures = listOf(Failure("tax.pdf", "no pages"), Failure(null, "no"))))
        compose.onNodeWithText("tax.pdf can’t be opened: no pages").assertIsDisplayed()
        compose.onNodeWithText("The file can’t be opened: no").assertIsDisplayed()
        compose.onNodeWithText("OK").performClick()
        assertEquals(listOf("seen"), done)
    }

    private val many = List(40) { Entry("${it + 1}", "Book ${it + 1}", 1, 1) }

    @Test
    fun aFileThatIsAddedToALongListIsInView() {
        show(Listed(many))
        compose.onNodeWithText("Book 1").assertIsDisplayed()
        listed = Listed(many, List(3) { Adding().apply { name = "new $it" } })
        compose.onNodeWithText("new 0").assertIsDisplayed()
    }

    @Test
    fun aDocumentThatWasAddedIsInViewAtTheTop() {
        show(Listed(many))
        compose.onNodeWithText("Book 1").assertIsDisplayed()
        // One alone would peek out behind the bar at the top.
        listed = Listed(List(5) { Entry("${100 + it}", "New $it", 1, 2) } + many)
        compose.onNodeWithText("New 0").assertIsDisplayed()
    }

    @Test
    fun aDocumentThatWasAddedDoesNotMoveAListThatWasScrolled() {
        show(Listed(many))
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(20)
        compose.onNodeWithText("Book 21").assertIsDisplayed()
        listed = Listed(listOf(Entry("99", "Newest", 1, 2)) + many)
        compose.onNodeWithText("Book 21").assertIsDisplayed()
    }

    @Test
    fun barsAndCutoutsAtTheSidesCoverNothing() {
        val sides = WindowInsetsCompat.Builder()
            .setInsets(WindowInsetsCompat.Type.navigationBars(), Insets.of(0, 0, 60, 0))
            .setInsets(WindowInsetsCompat.Type.displayCutout(), Insets.of(40, 0, 0, 0))
            .build()
        compose.setContent {
            DeviceConfigurationOverride(DeviceConfigurationOverride.WindowInsets(sides)) {
                MaterialTheme { ListScreen(Listed(two), actions) }
            }
        }
        val screen = compose.onAllNodes(isRoot())[0].fetchSemanticsNode().boundsInRoot
        val more = compose.onNodeWithContentDescription("More for A Novel").fetchSemanticsNode().boundsInRoot
        assertTrue("$more in $screen", more.right <= screen.right - 60)
        val row = compose.onNodeWithText("A Novel").fetchSemanticsNode().boundsInRoot
        assertTrue("$row", row.left >= 40)
    }

    @Test
    fun eachStopSaysWhatItStops() {
        show(Listed(emptyList(), listOf(Adding().apply { name = "a.pdf" }, Adding().apply { name = "b.pdf" })))
        compose.onNodeWithContentDescription("Stop b.pdf").performClick()
        assertEquals(listOf("stop b.pdf"), done)
    }

    @Test
    fun aRemovalThatFailedSaysSo() {
        show(Listed(two, failures = listOf(Failure("A Novel", "no", removing = true))))
        compose.onNodeWithText("A Novel can’t be removed: no").assertIsDisplayed()
    }

    @Test
    fun theListSaysHowFarTheReaderHasCome() {
        val entries = listOf(0f, 0.004f, 0.428f, 0.999f, 1f).mapIndexed { at, progress ->
            Entry("${at + 1}", "Book $at", 1, 1, progress)
        }
        show(Listed(entries + two))
        // Only the very end is 100 %.
        for (percent in listOf("1 %", "42 %", "99 %", "100 %")) {
            compose.onNodeWithText("· $percent", substring = true).assertExists()
        }
        compose.onNodeWithText("· 0 %", substring = true).assertExists()
        // Two that weren't moved in yet.
        assertEquals(5, compose.onAllNodesWithText(" · ", substring = true).fetchSemanticsNodes().size)
    }

    private val sent = listOf(
        Entry("20", "Invoice", 1, 9, fromOtherApp = true),
        Entry("21", "Ticket", 1, 8, fromOtherApp = true),
    )

    private fun topOf(text: String) = compose.onNodeWithText(text).fetchSemanticsNode().boundsInRoot.top

    @Test
    fun documentsFromOtherAppsAreInAGroupBelowTheOthers() {
        show(Listed(sent + two))
        val order = listOf("A Novel", "Untitled", "Opened from other apps", "Invoice", "Ticket")
        assertEquals(order, order.sortedBy(::topOf))
        compose.onNodeWithText("Opened from other apps").assert(keyIsDefined(SemanticsProperties.Heading))
        listed = Listed(two)
        compose.onNodeWithText("Opened from other apps").assertDoesNotExist()
        compose.onNodeWithText("Remove all").assertDoesNotExist()
    }

    @Test
    fun theWholeGroupIsRemovedAfterAQuestion() {
        show(Listed(sent + two))
        compose.onNodeWithText("Remove all").performClick()
        compose.onNodeWithText("Remove 2 documents?").assertIsDisplayed()
        compose.onNodeWithText("Cancel").performClick()
        assertEquals(emptyList<String>(), done)
        compose.onNodeWithText("Remove all").performClick()
        compose.onNodeWithText("Remove").performClick()
        assertEquals(listOf("remove 20", "remove 21"), done)
        compose.onNodeWithText("Remove 2 documents?").assertDoesNotExist()
        listed = Listed(sent.take(1))
        compose.onNodeWithText("Remove all").performClick()
        compose.onNodeWithText("Remove 1 document?").assertIsDisplayed()
    }

    @Test
    fun aDocumentFromAnotherAppCanBeMovedToTheOthers() {
        show(Listed(sent + two))
        compose.onNodeWithContentDescription("More for A Novel").performClick()
        compose.onNodeWithText("Move to my documents").assertDoesNotExist()
        compose.onNodeWithText("Remove").performClick()
        compose.onNodeWithText("Cancel").performClick()
        // Else it is below the end of the small screen.
        listed = Listed(sent)
        compose.onNodeWithContentDescription("More for Ticket").performClick()
        compose.onNodeWithText("Move to my documents").performClick()
        assertEquals(listOf("keep 21"), done)
    }

    @Test
    fun aDocumentThatWasAddedIsInViewAboveTheGroup() {
        // They come first by when they were read, but are shown last.
        show(Listed(sent + many))
        compose.onNodeWithText("Book 1").assertIsDisplayed()
        listed = Listed(sent + List(5) { Entry("${100 + it}", "New $it", 1, 2) } + many)
        compose.onNodeWithText("New 0").assertIsDisplayed()
    }
}
