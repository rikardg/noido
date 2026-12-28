package io.github.rikardg.noido

import android.app.Application
import android.net.Uri
import android.os.Looper
import androidx.lifecycle.ViewModelStore
import java.io.File
import java.io.IOException
import java.io.InputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

@RunWith(RobolectricTestRunner::class)
class OpenedTest {
    private val app: Application = RuntimeEnvironment.getApplication()
    private val waiting = ArrayDeque<Runnable>()
    private val opened = Opened(app) { waiting += it }
    private val screen = ScreenSize(80.0, 160.0)

    private fun uri(name: String): Uri {
        val uri = Uri.parse("content://test/$name")
        shadowOf(app.contentResolver).registerInputStreamSupplier(uri) { fixture(name).inputStream() }
        return uri
    }

    private fun work() {
        while (waiting.isNotEmpty()) waiting.removeFirst().run()
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun assertClosed(document: Document) {
        val why = assertThrows(IOException::class.java) { document.drawPage(0, 10, 10) }
        assertEquals("the document is closed", why.message)
    }

    private fun pages() = (opened.showing as Showing.Pages).document

    @Test
    fun aFileIsOpenedInTheBackground() {
        opened.open(uri("text.pdf"), screen)
        assertEquals(Showing.Opening, opened.showing)
        work()
        assertEquals(2, pages().pages.size)
    }

    @Test
    fun aFileThatIsNoDocumentSaysWhy() {
        opened.open(uri("zero-pages.pdf"), screen)
        work()
        assertEquals(Showing.Failed(null, "no pages"), opened.showing)
    }

    @Test
    fun aFileThatCannotBeReadSaysSo() {
        // The other app may take back its permission, or crash.
        val uri = Uri.parse("content://test/secret")
        shadowOf(app.contentResolver).registerInputStreamSupplier(uri) { throw SecurityException("no") }
        opened.open(uri, screen)
        work()
        assertTrue("${opened.showing}", opened.showing is Showing.Failed)
    }

    @Test
    fun anotherDocumentStartsAtItsTopAndClosesTheFirst() {
        opened.open(uri("text.pdf"), screen)
        work()
        val first = pages()
        opened.place = Place(1, 50f)
        opened.open(uri("two-pages.pdf"), screen)
        work()
        assertClosed(first)
        assertEquals(Place(0, 0f), opened.place)
        pages().drawPage(0, 10, 10)
    }

    @Test
    fun aFileThatNeverArrivesDoesNotHoldUpTheNext() {
        opened.open(uri("text.pdf"), screen)
        val slow = waiting.removeFirst()
        opened.leave()
        opened.open(uri("mixed-sizes.pdf"), screen)
        work()
        assertEquals(4, pages().pages.size)
        slow.run()
        work()
        assertEquals(4, pages().pages.size)
        pages().drawPage(0, 10, 10)
    }

    @Test
    fun leavingStopsTheCopy() {
        var reads = 0
        val uri = Uri.parse("content://test/endless")
        shadowOf(app.contentResolver).registerInputStreamSupplier(uri) {
            object : InputStream() {
                override fun read() = 0

                override fun read(to: ByteArray, from: Int, length: Int): Int {
                    if (++reads == 3) opened.leave()
                    check(reads < 10)
                    return length
                }
            }
        }
        opened.open(uri, screen)
        work()
        assertEquals(3, reads)
        assertEquals(Showing.Nothing, opened.showing)
        assertNothingLeft()
    }

    private fun assertNothingLeft() =
        assertEquals(emptyList<String>(), File(app.cacheDir, "open").list().orEmpty().toList())

    @Test
    fun noCopyIsLeftBehind() {
        opened.open(uri("text.pdf"), screen)
        work()
        assertNothingLeft()
        opened.open(uri("zero-pages.pdf"), screen)
        work()
        assertNothingLeft()
    }

    @Test
    fun aCopyThatWasCutShortWithTheAppGoesAtTheNextStart() {
        File(app.cacheDir, "open").mkdirs()
        File(app.cacheDir, "open/half").writeText("half")
        Opened(app) { waiting += it }
        assertNothingLeft()
    }

    @Test
    fun onlyTheLastOfTwoIsShown() {
        opened.open(uri("text.pdf"), screen)
        opened.open(uri("mixed-sizes.pdf"), screen)
        work()
        assertEquals(4, pages().pages.size)
    }

    @Test
    fun leavingWhileItOpensIsAtOnce() {
        opened.open(uri("text.pdf"), screen)
        opened.leave()
        assertEquals(Showing.Nothing, opened.showing)
        work()
        assertEquals(Showing.Nothing, opened.showing)
    }

    @Test
    fun leavingClosesTheDocument() {
        opened.open(uri("text.pdf"), screen)
        work()
        val document = pages()
        opened.leave()
        assertEquals(Showing.Nothing, opened.showing)
        assertClosed(document)
    }

    @Test
    fun theDocumentIsClosedWithTheApp() {
        val store = ViewModelStore()
        store.put("opened", opened)
        opened.open(uri("text.pdf"), screen)
        work()
        val document = pages()
        store.clear()
        assertClosed(document)
    }
}
