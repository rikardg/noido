package io.github.rikardg.noido

import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

/** The stories in `stories/` that are for Android, each as a test of its own. */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class StoriesTest(private val name: String) {
    @get:Rule
    val compose = createEmptyComposeRule()

    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun story() {
        val story = Story.read(name, Steps.read())
        // Shown if it fails, also where the app itself does.
        println(story.title)
        val driver = StoryDriver(compose, folder.root, story.document)
        try {
            for (step in story.steps) {
                println(step.place)
                try {
                    driver.carryOut(step.shape, step.texts)
                } catch (why: StepFailed) {
                    throw AssertionError("${step.place}\n    ${why.message}", why)
                }
            }
        } finally {
            driver.finish()
        }
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun names(): List<String> = Steps.read().let { known ->
            Story.names().filter { "android" in Story.read(it, known).apps }
        }
    }
}
