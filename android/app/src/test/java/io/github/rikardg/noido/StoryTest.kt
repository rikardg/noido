package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/** That a mistake in a story is noticed, instead of a story that never runs. */
class StoryTest {
    private val known = Steps.read()

    private fun read(steps: String, apps: String = "android") =
        Story.parse("a.story", "A title\n\napps: $apps\ndocument: garden.md\n\n$steps", known)

    private fun wrong(why: String, story: () -> Unit) =
        assertEquals(why, assertThrows(WrongStory::class.java) { story() }.message)

    /** Also those for the other app. */
    @Test
    fun allStoriesCanBeRead() {
        for (name in Story.names()) Story.read(name, known)
    }

    @Test
    fun aStoryIsRead() {
        val story = read("read on to \"the gate\"\nquit\nopen again\nexpect reading at \"the gate\"", "desktop, android")
        assertEquals("A title", story.title)
        assertEquals(listOf("desktop", "android"), story.apps)
        assertEquals("garden.md", story.document)
        assertEquals(listOf("read on to \"…\"", "quit", "open again", "expect reading at \"…\""), story.steps.map { it.shape })
        assertEquals(listOf("the gate"), story.steps[0].texts)
        assertEquals("stories/a.story:7: quit", story.steps[1].place)
    }

    @Test
    fun aStepCanHaveSeveralTexts() {
        val steps = read("expect highlights \"a\"\nexpect highlights \"a\", \"b\", \"c\"", "desktop").steps
        assertEquals(listOf("expect highlights \"…\", …").let { it + it }, steps.map { it.shape })
        assertEquals(listOf("a", "b", "c"), steps[1].texts)
    }

    @Test
    fun aStoryNeedsItsTitleAppsAndDocument() {
        fun parse(text: String): () -> Unit = { Story.parse("a.story", text, known) }
        wrong("stories/a.story:1: no title", parse(""))
        wrong("stories/a.story:1: no title", parse("\nA title"))
        wrong("stories/a.story:1: no title", parse("apps: android"))
        wrong("stories/a.story:2: no apps: before the first step", parse("A title\nquit"))
        wrong("stories/a.story:3: no document: before the first step", parse("A title\napps: android\nquit"))
        wrong("stories/a.story:3: a second apps:", parse("A title\napps: android\napps: desktop"))
        wrong("stories/a.story:3: a second document:", parse("A title\ndocument: garden.md\ndocument: garden.md"))
        wrong("stories/a.story:2: no such file in fixtures/: none.md", parse("A title\ndocument: none.md"))
    }

    @Test
    fun anUnknownAppOrStepIsWrong() {
        wrong("stories/a.story:3: unknown app: andriod") { read("quit", "andriod") }
        wrong("stories/a.story:6: no such step in steps.txt: quit now") { read("quit now") }
        wrong("stories/a.story:6: no such step in steps.txt: read on to") { read("read on to") }
        wrong("stories/a.story:6: android doesn't have the step: quit at once") { read("quit at once", "desktop, android") }
    }

    @Test
    fun aTextWithoutAnEndOrWithNothingInItIsWrong() {
        wrong("stories/a.story:6: a \" is missing: see \"a") { read("see \"a") }
        wrong("stories/a.story:6: an empty text: see \" \"") { read("see \" \"") }
    }

    @Test
    fun aStoryThatExpectsNothingIsWrong() = wrong("stories/a.story:7: it expects nothing") { read("quit\nopen again") }

    @Test
    fun openingAgainNeedsNoidoClosedSinceTheLastTime() {
        wrong("stories/a.story:6: nothing closes noido before this: open again") { read("open again") }
        wrong("stories/a.story:8: nothing closes noido before this: open again") { read("quit\nopen again\nopen again") }
    }

    @Test
    fun aListThatCannotBeReadIsWrong() {
        wrong("stories/steps.txt:2: no | between the apps and the step") { Steps.parse("# a\nquit") }
        wrong("stories/steps.txt:1: unknown app: ios") { Steps.parse("ios | quit") }
        wrong("stories/steps.txt:2: there already: quit") { Steps.parse("desktop | quit\nandroid | quit") }
    }
}
