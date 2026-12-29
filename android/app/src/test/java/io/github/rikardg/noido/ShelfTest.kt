package io.github.rikardg.noido

import java.io.File
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The calls to Rust; `shelf.rs` has the tests of what they do. */
class ShelfTest {
    @get:Rule
    val folder = TemporaryFolder()

    private var time = 1L
    private val dir by lazy { File(folder.root, "documents") }
    private val shelf by lazy { Shelf(dir) { time++ } }

    private fun add(contents: String, title: String?, name: String? = "å.md"): String {
        val copy = shelf.begin()
        copy.file.writeText(contents)
        copy.cover.writeText("picture of $contents")
        return copy.finish(title, Origin(name, "content://a/b", true))
    }

    @Test
    fun documentsAreListedWithWhatIsKnown() {
        val first = add("first", "Första 📖")
        val second = add("more", null)
        val entries = listOf(
            Entry(second, "å.md", 4, 4, fromOtherApp = true),
            Entry(first, "Första 📖", 5, 2, fromOtherApp = true),
        )
        assertEquals(entries, shelf.entries())
        assertEquals("first", shelf.file(first).readText())
        assertEquals("picture of more", shelf.cover(second).readText())
        shelf.readNow(first)
        assertEquals(listOf(first, second), shelf.entries().map { it.id })
        assertEquals(listOf(first, second), Shelf(dir).entries().map { it.id })
    }

    @Test
    fun aDocumentMayHaveNoNameAtAll() {
        add("words", null, null)
        assertEquals("", shelf.entries().single().title)
    }

    @Test
    fun anEmptyShelfHasNoDocuments() = assertEquals(emptyList<Entry>(), shelf.entries())

    @Test
    fun aRemovedDocumentIsGone() {
        val id = add("words", null)
        val file = shelf.file(id)
        shelf.remove(id)
        assertEquals(emptyList<Entry>(), shelf.entries())
        assertFalse(file.exists())
        val why = assertThrows(IOException::class.java) { shelf.file(id) }
        assertEquals("the document is not in noido any more", why.message)
        assertThrows(IOException::class.java) { shelf.remove(id) }
        assertThrows(IOException::class.java) { shelf.readNow(id) }
    }

    @Test
    fun aCopyIsGivenUpUntilItIsListed() {
        val copy = shelf.begin()
        copy.file.writeText("words")
        copy.giveUp()
        assertFalse(copy.file.exists())
        val listed = shelf.begin()
        listed.file.writeText("words")
        listed.finish(null, Origin(null))
        listed.giveUp()
        assertEquals(1, shelf.entries().size)
    }

    @Test
    fun aFolderThatCannotBeMadeSaysWhy() {
        val file = folder.newFile()
        val why = assertThrows(IOException::class.java) { Shelf(file) }
        assertTrue(why.message!!.isNotEmpty())
    }

    @Test
    fun aDocumentGivesItsTitle() {
        val screen = ScreenSize(80.0, 160.0)
        Document.open(fixture("properties.pdf"), screen).use { assertTrue(it.title()!!.isNotEmpty()) }
        Document.open(fixture("two-pages.pdf"), screen).use { assertNull(it.title()) }
    }

    @Test
    fun thePlaceIsKeptWithTheProgress() {
        val id = add("words", null)
        assertNull(shelf.place(id))
        assertNull(shelf.entries().single().progress)
        shelf.setPlace(id, "3 12.5", 0.25f)
        assertEquals("3 12.5", Shelf(dir).place(id))
        assertEquals(0.25f, shelf.entries().single().progress)
        shelf.remove(id)
        assertNull(shelf.place(id))
        assertThrows(IOException::class.java) { shelf.setPlace(id, "3 12.5", 0.25f) }
    }

    @Test
    fun theZoomIsKept() {
        val id = add("words", null)
        assertNull(shelf.zooms(id))
        shelf.setZooms(id, Zooms(upright = 1.5f, onItsSide = 0f, twoPages = 2f))
        assertEquals(Zooms(upright = 1.5f, onItsSide = 0f, twoPages = 2f), Shelf(dir).zooms(id))
    }

    @Test
    fun howItIsReadOnItsSideIsKept() {
        val id = add("words", null)
        assertNull(shelf.onItsSide(id))
        assertNull(shelf.firstAlone(id))
        for (way in Way.entries) {
            shelf.setOnItsSide(id, way)
            assertEquals(way, Shelf(dir).onItsSide(id))
        }
        for (alone in listOf(false, true)) {
            shelf.setFirstAlone(id, alone)
            assertEquals(alone, Shelf(dir).firstAlone(id))
        }
        assertNull(shelf.turning(id))
        // From another version of the app, perhaps.
        Native.setOnItsSide(Native.openShelf(dir.path), id, "three-pages")
        assertNull(shelf.onItsSide(id))
    }

    @Test
    fun theChoiceToTurnPagesIsKept() {
        val id = add("words", null)
        assertNull(shelf.turning(id))
        shelf.setTurning(id, true)
        assertEquals(true, Shelf(dir).turning(id))
        shelf.setTurning(id, false)
        assertEquals(false, shelf.turning(id))
    }

    @Test
    fun aDocumentFromAnotherAppIsKept() {
        val id = add("words", null)
        assertTrue(shelf.entries().single().fromOtherApp)
        shelf.keep(id)
        assertFalse(Shelf(dir).entries().single().fromOtherApp)
    }

    private fun addFrom(link: String?, changed: Long, contents: String = "words"): String {
        val copy = shelf.begin()
        copy.file.writeText(contents)
        return copy.finish(null, Origin("a.md", link, changed = changed))
    }

    @Test
    fun theOriginalAndItsDateAreKnown() {
        val id = addFrom("content://a/b", 5)
        assertEquals(Original("content://a/b", 5), shelf.original(id))
        shelf.passOver(id, 9)
        assertEquals(Original("content://a/b", 9), shelf.original(id))
        assertNull(shelf.original(addFrom(null, 5, "others")))
        assertNull("without a date", shelf.original(addFrom("content://a/c", 0, "more")))
    }

    @Test
    fun aNewVersionReplacesTheOldOne() {
        val id = addFrom("content://a/b", 5)
        val copy = shelf.begin()
        copy.file.writeText("new words")
        assertTrue(copy.replace(id, 9))
        copy.giveUp()
        assertEquals("new words", shelf.file(id).readText())
        assertEquals(Original("content://a/b", 9), shelf.original(id))
        assertEquals(9, shelf.entries().single().bytes)
        val same = shelf.begin()
        same.file.writeText("new words")
        assertFalse(same.replace(id, 11))
        assertThrows(IOException::class.java) { shelf.begin().replace(id, 12) }
    }
}
