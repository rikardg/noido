package io.github.rikardg.noido

import android.graphics.Bitmap
import android.graphics.Color
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

/** Against the Rust library, built for the desktop. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class DocumentTest {
    private val phone = ScreenSize(80.0, 160.0)

    private fun open(name: String) = Document.open(fixture(name), phone)

    private fun Bitmap.hasInk(): Boolean {
        val pixels = IntArray(width * height)
        getPixels(pixels, 0, width, 0, 0, width, height)
        return pixels.any { it != Color.WHITE }
    }

    /**
     * What a bitmap makes of these bytes. Android has red first in memory;
     * Robolectric on the desktop has blue first.
     */
    private fun rgba(vararg colour: Int): Int {
        val bytes = ByteBuffer.allocateDirect(4)
        for (byte in colour + 255) bytes.put(byte.toByte())
        bytes.rewind()
        val bitmap = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)
        bitmap.copyPixelsFromBuffer(bytes)
        return bitmap.getPixel(0, 0)
    }

    @Test
    fun everyFormatOpensAndIsDrawn() {
        for (name in listOf("text.pdf", "book.epub", "sample.md", "comic.cbz")) {
            open(name).use { assertTrue(name, it.drawPage(0, 200, 300).hasInk()) }
        }
    }

    @Test
    fun aPdfHasThePagesOfItsFile() {
        open("mixed-sizes.pdf").use {
            val small = PageSize(595f, 842f)
            assertEquals(3, it.pages.count { page -> page == small })
            assertEquals(1, it.pages.count { page -> page == PageSize(1190f, 1684f) })
        }
    }

    @Test
    fun textIsLaidOutForTheScreen() {
        open("sample.md").use {
            val page = it.pages[0]
            assertEquals(2f, page.height / page.width, 0.01f)
        }
    }

    @Test
    fun coloursAreInTheirPlaces() {
        // Red over blue. The page is an image of 1 × 2 pixels.
        open("comic-oriented.cbz").use {
            val page = it.drawPage(0, 10, 20)
            assertEquals(rgba(255, 0, 0), page.getPixel(0, 0))
            assertEquals(rgba(0, 0, 255), page.getPixel(0, page.height - 1))
        }
    }

    @Test
    fun aPartIsWhatTheWholePageHasThere() {
        open("text.pdf").use {
            val whole = it.drawPart(0, 1f, 0, 0, 400, 400)
            val part = it.drawPart(0, 1f, 60, 60, 200, 40)
            assertTrue(part.hasInk())
            assertEquals(200 to 40, part.width to part.height)
            assertTrue(part.sameAs(Bitmap.createBitmap(whole, 60, 60, 200, 40)))
        }
    }

    @Test
    fun aSmallPageAfterALargeOneIsWhole() {
        open("black.pdf").use {
            it.drawPage(0, 300, 300)
            val page = it.drawPage(0, 7, 5)
            assertEquals(7 to 5, page.width to page.height)
            assertEquals(Color.BLACK, page.getPixel(6, 4))
        }
    }

    @Test
    fun aFileThatCannotBeOpenedSaysWhy() {
        val why = assertThrows(IOException::class.java) { open("zero-pages.pdf") }
        assertEquals("no pages", why.message)
        assertThrows(IOException::class.java) { open("no such file") }
    }

    @Test
    fun wrongNumbersAreExceptions() {
        open("text.pdf").use {
            assertThrows(IOException::class.java) { it.drawPage(99, 10, 10) }
            assertThrows(IOException::class.java) { it.drawPage(-1, 10, 10) }
            assertThrows(IllegalArgumentException::class.java) { it.drawPage(0, 0, 10) }
            assertThrows(IllegalArgumentException::class.java) { it.drawPage(0, 60_000, 60_000) }
        }
    }

    @Test
    fun aClosedDocumentIsAnException() {
        val document = open("text.pdf")
        document.close()
        document.close()
        document.releaseMemory()
        val why = assertThrows(IOException::class.java) { document.drawPage(0, 10, 10) }
        assertEquals("the document is closed", why.message)
    }

    @Test
    fun aBufferThatIsTooSmallIsRefused() {
        val handle = Native.open(fixture("text.pdf").path, 80.0, 160.0, 0.0, 0.0)
        val small = ByteBuffer.allocateDirect(10 * 10 * 4 - 1)
        assertThrows(IOException::class.java) { Native.drawPage(handle, 0, 10, 10, small) }
        val onHeap = ByteBuffer.allocate(10 * 10 * 4)
        assertThrows(IOException::class.java) { Native.drawPage(handle, 0, 10, 10, onHeap) }
        Native.close(handle)
    }

    @Test
    fun aPageIsDrawnAfterMemoryWasReleased() {
        open("text.pdf").use {
            it.drawPage(0, 100, 100)
            it.releaseMemory()
            assertTrue(it.drawPage(0, 100, 100).hasInk())
        }
    }

    @Test
    fun theBuffersGoWithTheMemory() {
        open("text.pdf").use {
            it.drawPage(0, 100, 100)
            assertTrue(Document.keptBytes() >= 100 * 100 * 4)
            it.releaseMemory()
            assertEquals(0, Document.keptBytes())
        }
    }

    @Test
    fun aSavedPlaceIsFoundAgain() {
        for (name in listOf("mixed-sizes.pdf", "layout.md")) {
            val saved = open(name).use { it.save(Place(2, 40.5f)) }
            open(name).use { assertEquals(name, Place(2, 40.5f), it.find(saved)) }
        }
    }

    @Test
    fun aSavedPlaceIsFoundInAnotherLayout() {
        val saved = open("layout.md").use { it.save(Place(2, 40f)) }
        Document.open(fixture("layout.md"), ScreenSize(100.0, 130.0)).use {
            val found = it.find(saved)
            assertTrue("$found", found != null && found.page in it.pages.indices)
        }
    }

    @Test
    fun whatIsNoPlaceIsNotFound() = open("text.pdf").use { assertEquals(null, it.find("here")) }

    @Test
    fun booksAreTurnedAndOtherDocumentsScrolled() {
        open("book.epub").use { assertTrue(it.isTurned()) }
        open("text.pdf").use { assertTrue(!it.isTurned()) }
    }

    @Test
    fun aDocumentGivesItsOutline() {
        open("outline.pdf").use {
            val outline = it.outline()
            assertEquals(Heading(0, "Chapter 1", true, Goes.To(Place(0, 92f))), outline[0])
            assertEquals(Heading(1, "Section 1.1", true, Goes.To(Place(1, 192f))), outline[1])
            assertEquals(Heading(2, "Deep", false, Goes.To(Place(2, 0f))), outline[2])
            assertEquals(Goes.Web("https://example.org/"), outline.first { it.title == "Chapter 2" }.goes)
            assertEquals(null, outline.first { it.title == "Part" }.goes)
            assertTrue(outline.any { it.title == "Åsa" })
        }
        open("comic.cbz").use { assertEquals(emptyList<Heading>(), it.outline()) }
    }

    @Test
    fun aPageGivesItsLinks() {
        open("links.pdf").use {
            val links = it.links(0)
            assertEquals(Link(listOf(Area(72f, 82f, 100f, 20f)), Goes.To(Place(1, 192f))), links[0])
            val web = links.first { it.goes == Goes.Web("https://example.org/") }
            assertEquals("it is over two lines", 2, web.areas.size)
            assertEquals(emptyList<Link>(), it.links(1))
            assertThrows(IOException::class.java) { it.links(3) }
        }
    }

    @Test
    fun aClosedDocumentHasNoOutlineAndNoLinks() {
        val document = open("links.pdf")
        document.close()
        assertThrows(IOException::class.java) { document.outline() }
        assertThrows(IOException::class.java) { document.links(0) }
    }
}
