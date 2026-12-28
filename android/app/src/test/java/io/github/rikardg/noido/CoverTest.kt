package io.github.rikardg.noido

import android.graphics.Bitmap
import android.graphics.Color
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class CoverTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Before
    fun bitmaps() = setUpBitmaps()

    /** A page 20 pixels wide, with this many pixels of ink in each row. */
    private fun page(vararg ink: Int) = IntArray(20 * ink.size) { at ->
        if (at % 20 < ink[at / 20]) Color.BLUE else Color.WHITE
    }

    @Test
    fun aPictureIsWithoutTheMarginsAroundIt() =
        assertEquals(2..5, pictureRows(page(0, 0, 20, 20, 20, 20, 0), 20))

    @Test
    fun aPictureThatFillsThePageIsAllOfIt() =
        assertEquals(0..4, pictureRows(page(20, 20, 20, 20, 20), 20))

    @Test
    fun whiteInsideAPictureStays() =
        assertEquals(1..7, pictureRows(page(0, 20, 20, 20, 0, 0, 20, 20), 20))

    @Test
    fun aPageOfTextIsNoPicture() = assertNull(pictureRows(page(0, 0, 9, 14, 12, 0, 15, 8), 20))

    /** A line under a heading, for one, or the frame of a table. */
    @Test
    fun aLineAcrossThePageIsNoPicture() = assertNull(pictureRows(page(0, 0, 20, 0, 0, 12, 9), 20))

    @Test
    fun anEmptyPageIsNoPicture() = assertNull(pictureRows(page(0, 0, 0, 0), 20))

    /** A book whose first page is a blue picture, higher than it is wide. */
    private fun book(): File {
        val picture = Bitmap.createBitmap(200, 300, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.BLUE) }
        val file = folder.newFile("book.epub")
        ZipOutputStream(file.outputStream()).use { zip ->
            fun put(name: String, text: String) {
                zip.putNextEntry(ZipEntry(name))
                zip.write(text.toByteArray())
            }
            put("mimetype", "application/epub+zip")
            put(
                "META-INF/container.xml",
                """<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles>
                <rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>""",
            )
            put(
                "book.opf",
                """<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
                <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>A Book</dc:title>
                <dc:identifier id="id">1</dc:identifier><dc:language>en</dc:language></metadata>
                <manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/>
                <item id="p" href="p.png" media-type="image/png" properties="cover-image"/></manifest>
                <spine><itemref idref="c"/></spine></package>""",
            )
            put(
                "c.xhtml",
                """<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Cover</title></head>
                <body><img src="p.png" alt=""/></body></html>""",
            )
            zip.putNextEntry(ZipEntry("p.png"))
            picture.compress(Bitmap.CompressFormat.PNG, 100, zip)
        }
        return file
    }

    @Test
    fun theCoverOfABookStartsWithThePicture() {
        Document.open(book(), ScreenSize(80.0, 160.0)).use {
            val cover = coverOf(it)
            val middle = cover.width / 2
            assertNotEquals(Color.WHITE, cover.getPixel(middle, 0))
            assertNotEquals(Color.WHITE, cover.getPixel(middle, cover.height - 1))
        }
    }

    @Test
    fun aPageOfTextKeepsItsMargin() {
        Document.open(fixture("text.pdf"), ScreenSize(80.0, 160.0)).use {
            val cover = coverOf(it)
            assertEquals(COVER_WIDTH, cover.width)
            assertTrue((0 until cover.width).all { x -> cover.getPixel(x, 0) == Color.WHITE })
        }
    }
}
