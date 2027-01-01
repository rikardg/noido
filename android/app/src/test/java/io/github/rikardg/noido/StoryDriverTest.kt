package io.github.rikardg.noido

import android.graphics.Color
import android.view.View
import android.view.ViewGroup.LayoutParams
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

/** That the driver notices what is wrong. Otherwise a story could pass whatever the app does. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class StoryDriverTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    @get:Rule
    val folder = TemporaryFolder()

    private val driver by lazy { StoryDriver(compose, folder.root, "garden-diary.md") }
    private val known = Steps.read()

    @After
    fun finish() = driver.finish()

    /** Carries out steps, each with what is wrong with it, or nothing where it goes well. */
    private fun goWrong(vararg steps: Pair<String, String>) {
        for ((step, expected) in steps) {
            val (found, texts) = known.find(step)
            val why = try {
                driver.carryOut(found.shape, texts)
                ""
            } catch (why: StepFailed) {
                why.message
            }
            assertEquals(step, expected, why)
        }
    }

    @Test
    fun anotherPlaceThanTheOneShownIsNoticed() = goWrong(
        "expect reading at \"The gate stuck\"" to "",
        "expect reading at \"Entry 213 says\"" to "no whole line of the words is on the part that is shown",
        "expect reading at \"old ones\"" to "not in the document: old ones",
        "expect reading at \"the\"" to "more than once in the document: the",
        "read on to \"Entry 213 says\"" to "",
        "expect reading at \"Entry 213 says\"" to "",
        "expect reading at \"The gate stuck\"" to "no whole line of the words is on the part that is shown",
    )

    @Test
    fun aChangedFileIsToBeSeenFirst() = goWrong(
        "add paragraph at top: \"A wet spring.\"" to "",
        "read on to \"Entry 213 says\"" to "the file has changed: `see` what is new in it first",
        "quit" to "",
        "open again" to "",
        "expect reading at \"The gate stuck\"" to "the file has changed: `see` what is new in it first",
        "take new version" to "",
        "see \"A dry spring.\"" to "not in the document: A dry spring.",
        "see \"A wet spring.\"" to "",
        "expect reading at \"A wet spring.\"" to "",
    )

    @Test
    fun aStepThatCannotBeDoneNowIsNoticed() = goWrong(
        "open again" to "noido is still open",
        "come back" to "noido is in front already, or was quit",
        "Android closes the app" to "noido is in front: `leave app` first",
        "leave app" to "",
        "turn device" to "another app is in front: `come back` first",
        "come back" to "",
        "expect reading at \"The gate stuck\"" to "",
        "quit" to "",
        "quit" to "noido is closed",
        "turn device" to "noido is closed",
        "come back" to "noido is in front already, or was quit",
        "highlight \"the gate\"" to "the Android driver can't do this step yet",
    )

    /** Else the stories would only show that the page is kept. */
    @Test
    fun thePlaceIsPartwayDownAPage() {
        goWrong("read on to \"Entry 213 says\"" to "")
        val place = driver.view!!.place!!
        assertTrue("$place", place.y > 50)
    }

    @Test
    fun thePagesAreDrawnAgainInAnAppThatComesBack() {
        goWrong("leave app" to "")
        assertFalse(driver.view!!.isDrawn)
        goWrong("come back" to "", "see \"The gate stuck\"" to "", "expect reading at \"The gate stuck\"" to "")
    }

    /** The words are where they belong, but something else is there on the screen. */
    @Test
    fun wordsThatAreNotDrawnAreNoticed() {
        goWrong("expect reading at \"The gate stuck\"" to "")
        compose.runOnUiThread {
            val cover = View(driver.activity).apply { setBackgroundColor(Color.WHITE) }
            driver.activity.addContentView(cover, LayoutParams(MATCH_PARENT, MATCH_PARENT))
        }
        goWrong("expect reading at \"The gate stuck\"" to "the words aren't drawn where they belong")
    }
}
