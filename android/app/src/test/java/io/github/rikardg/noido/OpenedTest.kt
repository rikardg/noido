package io.github.rikardg.noido

import android.app.Application
import android.os.Looper
import androidx.lifecycle.ViewModelStore
import java.io.File
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

@RunWith(RobolectricTestRunner::class)
class OpenedTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val app: Application = RuntimeEnvironment.getApplication()
    private val waiting = ArrayDeque<Runnable>()
    private val shelf by lazy { Shelf(File(folder.root, "documents")) }
    private val opened by lazy { Opened(app, { shelf }) { waiting += it } }
    private val screen = ScreenSize(80.0, 160.0)

    @Before
    fun bitmaps() = setUpBitmaps()

    private fun entry(name: String): Entry {
        val copy = shelf.begin()
        fixture(name).copyTo(copy.file)
        return Entry(copy.finish(null, Origin(name)), name, 1, 1)
    }

    private fun work() {
        while (waiting.isNotEmpty()) waiting.removeFirst().run()
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun assertClosed(document: Document) {
        val why = assertThrows(IOException::class.java) { document.drawPage(0, 10, 10) }
        assertEquals("the document is closed", why.message)
    }

    private fun document() = (opened.showing as Showing.Pages).document

    private fun open(name: String): Entry {
        val entry = entry(name)
        opened.open(entry, screen)
        work()
        return entry
    }

    @Test
    fun aDocumentIsOpenedInTheBackground() {
        val entry = entry("text.pdf")
        opened.open(entry, screen)
        assertEquals(Showing.Opening(entry.id), opened.showing)
        work()
        assertEquals(2, document().pages.size)
    }

    @Test
    fun aDocumentThatCannotBeOpenedSaysWhyInTheList() {
        open("zero-pages.pdf")
        assertEquals(Showing.List, opened.showing)
        assertEquals(Failure("zero-pages.pdf", "no pages"), opened.failure)
        opened.forgetFailure()
        assertNull(opened.failure)
    }

    @Test
    fun aRemovedDocumentSaysSo() {
        val entry = entry("text.pdf")
        shelf.remove(entry.id)
        opened.open(entry, screen)
        work()
        assertTrue(opened.failure!!.why.isNotEmpty())
    }

    @Test
    fun theDocumentStaysOpenInTheListWithItsPlace() {
        val entry = open("text.pdf")
        val document = document()
        opened.place = Place(1, 50f)
        opened.leave()
        assertEquals(Showing.List, opened.showing)
        opened.open(entry, screen)
        assertSame(document, document())
        assertEquals(Place(1, 50f), opened.place)
        document.drawPage(0, 10, 10)
    }

    @Test
    fun anotherDocumentStartsAtItsTopAndClosesTheFirst() {
        open("text.pdf")
        val first = document()
        opened.place = Place(1, 50f)
        opened.leave()
        open("two-pages.pdf")
        assertClosed(first)
        assertEquals(Place(0, 0f), opened.place)
        document().drawPage(0, 10, 10)
    }

    @Test
    fun aDocumentThatWasLeftWhileItOpenedIsNotShown() {
        val entry = entry("text.pdf")
        opened.open(entry, screen)
        opened.leave()
        assertEquals(Showing.List, opened.showing)
        work()
        assertEquals(Showing.List, opened.showing)
    }

    @Test
    fun onlyTheLastOfTwoIsShown() {
        opened.open(entry("text.pdf"), screen)
        opened.leave()
        open("mixed-sizes.pdf")
        assertEquals(4, document().pages.size)
    }

    @Test
    fun aDocumentThatWasJustAddedIsShown() {
        val document = Document.open(fixture("text.pdf"), screen)
        opened.show("1", document)
        assertSame(document, document())
        assertEquals(Place(0, 0f), opened.place)
    }

    @Test
    fun aDocumentThatWasJustAddedDoesNotTakeTheReaderAway() {
        open("text.pdf")
        val reading = opened.showing
        val added = Document.open(fixture("two-pages.pdf"), screen)
        opened.show("99", added)
        assertSame(reading, opened.showing)
        assertClosed(added)
    }

    @Test
    fun theOpenDocumentAddedAgainIsAtItsPlace() {
        val entry = open("text.pdf")
        val first = document()
        opened.place = Place(1, 50f)
        opened.leave()
        val again = Document.open(fixture("text.pdf"), screen)
        opened.show(entry.id, again)
        assertSame(first, document())
        assertEquals(Place(1, 50f), opened.place)
        assertClosed(again)
    }

    @Test
    fun aDocumentIsClosedBeforeItIsRemoved() {
        val entry = open("text.pdf")
        val document = document()
        opened.leave()
        opened.forget("another")
        document.drawPage(0, 10, 10)
        opened.forget(entry.id)
        assertClosed(document)
    }

    @Test
    fun withoutMemoryOnlyAShownDocumentStaysOpen() {
        val entry = open("text.pdf")
        val document = document()
        opened.release()
        document.drawPage(0, 10, 10)
        opened.leave()
        opened.release()
        assertClosed(document)
        opened.open(entry, screen)
        work()
        document().drawPage(0, 10, 10)
    }

    @Test
    fun theDocumentIsClosedWithTheApp() {
        val store = ViewModelStore()
        store.put("opened", opened)
        open("text.pdf")
        val document = document()
        store.clear()
        assertClosed(document)
    }
}
