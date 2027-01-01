package io.github.rikardg.noido

import java.io.File

/** What is wrong with a story or with the list of steps, and where. */
class WrongStory(message: String) : Exception(message)

/** The steps there are: see `stories/steps.txt`. */
class Steps private constructor(private val known: List<Known>) {
    /** [shape] is the step with `"…"` for each text in it. */
    class Known(val shape: String, val apps: List<String>)

    /** The step that [text] is, and the texts in it. */
    fun find(text: String): Pair<Known, List<String>> {
        // What is between quotes is every second piece.
        val pieces = text.split('"')
        if (pieces.size % 2 == 0) throw WrongStory("a \" is missing: $text")
        val texts = pieces.filterIndexed { at, _ -> at % 2 == 1 }
        if (texts.any { it.isBlank() }) throw WrongStory("an empty text: $text")
        val shape = pieces.filterIndexed { at, _ -> at % 2 == 0 }.joinToString("\"…\"")
        // Any number of texts at the end.
        var one = shape
        while (one.endsWith(MORE)) one = one.removeSuffix(MORE)
        val step = known.find { it.shape == shape || it.shape == "$one, …" }
        return (step ?: throw WrongStory("no such step in steps.txt: $text")) to texts
    }

    companion object {
        private const val MORE = ", \"…\""

        fun read() = parse(stories.resolve("steps.txt").readText())

        fun parse(text: String): Steps {
            val known = mutableListOf<Known>()
            for ((line, step) in numbered(text)) {
                if (step.startsWith('#')) continue
                at("steps.txt", line) {
                    if ('|' !in step) throw WrongStory("no | between the apps and the step")
                    val shape = step.substringAfter('|').trim()
                    if (known.any { it.shape == shape }) throw WrongStory("there already: $shape")
                    known += Known(shape, appsIn(step.substringBefore('|')))
                }
            }
            return Steps(known)
        }
    }
}

/** A file in `stories/`. */
class Story private constructor(
    val title: String,
    val apps: List<String>,
    /** A file in `fixtures/`. */
    val document: String,
    val steps: List<Step>,
) {
    /** [place] is the file and line, and what it says. */
    class Step(val place: String, val shape: String, val texts: List<String>)

    companion object {
        private val CLOSING = setOf("quit", "quit at once", "close window")
        private const val OPENING = "open again"

        /** The names of all stories, without `.story`. */
        fun names(): List<String> = stories.list()!!.filter { it != "steps.txt" && !it.startsWith('.') }.map {
            // A story under another name would never run.
            if (!it.endsWith(".story")) throw WrongStory("stories/$it: not a .story file")
            it.removeSuffix(".story")
        }.sorted()

        fun read(name: String, known: Steps) = parse("$name.story", stories.resolve("$name.story").readText(), known)

        fun parse(file: String, text: String, known: Steps): Story {
            val lines = numbered(text)
            val title = lines.firstOrNull()?.takeIf { (line, text) -> line == 1 && header(text) == null }
                ?: throw WrongStory("stories/$file:1: no title")
            var apps: List<String>? = null
            var document: String? = null
            var closed = false
            val steps = mutableListOf<Step>()
            for ((line, step) in lines.drop(1)) at(file, line) {
                val header = header(step).takeIf { steps.isEmpty() }
                when (header?.first) {
                    "apps" -> {
                        if (apps != null) throw WrongStory("a second apps:")
                        apps = appsIn(header.second)
                    }
                    "document" -> {
                        if (document != null) throw WrongStory("a second document:")
                        if (!fixture(header.second).isFile) {
                            throw WrongStory("no such file in fixtures/: ${header.second}")
                        }
                        document = header.second
                    }
                    else -> {
                        val needed = apps ?: throw WrongStory("no apps: before the first step")
                        if (document == null) throw WrongStory("no document: before the first step")
                        val (found, texts) = known.find(step)
                        needed.find { it !in found.apps }?.let { throw WrongStory("$it doesn't have the step: $step") }
                        if (found.shape == OPENING && !closed) {
                            throw WrongStory("nothing closes noido before this: $step")
                        }
                        if (found.shape == OPENING || found.shape in CLOSING) closed = found.shape != OPENING
                        steps += Step("stories/$file:$line: $step", found.shape, texts)
                    }
                }
            }
            if (steps.none { it.shape.startsWith("expect") }) {
                throw WrongStory("stories/$file:${lines.last().first}: it expects nothing")
            }
            return Story(title.second, apps!!, document!!, steps)
        }

        /** The name and the value of a line with what a story needs before its steps. */
        private fun header(line: String): Pair<String, String>? {
            val name = line.substringBefore(':', "")
            return if (name == "apps" || name == "document") name to line.substringAfter(':').trim() else null
        }
    }
}

private val stories get() = File(System.getProperty("noido.stories")!!)

/** The lines of [text] with something in them, and their numbers. */
private fun numbered(text: String) =
    text.lines().mapIndexed { at, line -> at + 1 to line.trim() }.filter { (_, line) -> line.isNotEmpty() }

private fun appsIn(list: String) = list.split(',').map { it.trim() }.onEach {
    if (it != "desktop" && it != "android") throw WrongStory("unknown app: $it")
}

/** Says where it is, if something is wrong in [read]. */
private fun at(file: String, line: Int, read: () -> Unit) = try {
    read()
} catch (why: WrongStory) {
    throw WrongStory("stories/$file:$line: ${why.message}")
}
