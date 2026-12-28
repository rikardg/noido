package io.github.rikardg.noido

import android.app.Application
import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Looper
import android.system.ErrnoException
import android.system.OsConstants
import androidx.lifecycle.ViewModelStore
import java.io.File
import java.io.IOException
import java.io.InputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class LibraryTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val app: Application = RuntimeEnvironment.getApplication()
    private val waiting = ArrayDeque<Runnable>()
    private val dir by lazy { File(folder.root, "documents") }
    private val shelf by lazy { Shelf(dir) }
    private val library by lazy { Library(app, { shelf }) { waiting += it } }
    private val screen = ScreenSize(80.0, 160.0)
    private val ready = mutableListOf<Pair<String, Document>>()
    private val places = mutableListOf<Place?>()

    @Before
    fun bitmaps() = setUpBitmaps()

    private fun uri(name: String, stream: () -> InputStream = { fixture(name).inputStream() }): Uri {
        val uri = Uri.fromFile(File("/$name")).buildUpon().scheme("content").authority("test").build()
        shadowOf(app.contentResolver).registerInputStreamSupplier(uri, stream)
        return uri
    }

    private fun add(vararg uris: Uri) = library.add(uris.toList(), screen) { id, document, kept ->
        ready += id to document
        places += kept.place
    }

    private fun main() = shadowOf(Looper.getMainLooper()).idle()

    private fun work() {
        while (waiting.isNotEmpty()) waiting.removeFirst().run()
        main()
    }

    /** The folders of documents and of copies. */
    private fun folders() = dir.list().orEmpty().size

    @Test
    fun theListIsReadAtTheStart() {
        val copy = shelf.begin()
        copy.file.writeText("words")
        val id = copy.finish("Words", Origin(null))
        assertNull(library.entries)
        work()
        assertEquals(listOf(id), library.entries!!.map { it.id })
    }

    @Test
    fun aFileIsAddedWithItsTitleAndCover() {
        add(uri("properties.pdf"))
        assertEquals(1, library.adding.size)
        work()
        assertEquals(emptyList<Adding>(), library.adding)
        val entry = library.entries!!.single()
        assertEquals(ready.single().second.title(), entry.title)
        assertEquals(fixture("properties.pdf").length(), entry.bytes)
        val cover = BitmapFactory.decodeFile(shelf.cover(entry.id).path)
        assertEquals(COVER_WIDTH, cover.width)
        assertTrue("${cover.height}", cover.height in COVER_WIDTH..2 * COVER_WIDTH)
    }

    /** Knows a name and a date, like the app for files; [strict] ones refuse to be asked for more. */
    class Files : ContentProvider() {
        var strict = false
        var changed = 77_000L

        override fun onCreate() = true

        override fun query(uri: Uri, asked: Array<String>?, w: String?, a: Array<String>?, o: String?): Cursor {
            val known = mapOf<String, Any>("_display_name" to "Tax.pdf", "last_modified" to changed)
            require(!strict || asked!!.toList() == listOf("_display_name")) { "unknown column" }
            val columns = asked!!.filter { it in known }
            return MatrixCursor(columns.toTypedArray()).apply { addRow(columns.map { known[it] }) }
        }

        override fun getType(uri: Uri) = null

        override fun insert(uri: Uri, values: ContentValues?) = null

        override fun delete(uri: Uri, w: String?, a: Array<String>?) = 0

        override fun update(uri: Uri, values: ContentValues?, w: String?, a: Array<String>?) = 0
    }

    private fun about() = shelf.file(library.entries!!.single().id).resolveSibling("about.toml").readText()

    @Test
    fun theNameAndTheDateOfTheFileAreKept() {
        Robolectric.setupContentProvider(Files::class.java, "test")
        add(uri("two-pages.pdf"))
        work()
        assertEquals("Tax.pdf", library.entries!!.single().title)
        assertTrue(about(), "file-changed = 77000" in about())
    }

    @Test
    fun anAppThatGivesNoDateStillGivesTheName() {
        Robolectric.setupContentProvider(Files::class.java, "test").strict = true
        add(uri("two-pages.pdf"))
        work()
        assertEquals("Tax.pdf", library.entries!!.single().title)
        assertTrue(about(), "file-changed" !in about())
    }

    @Test
    fun aSingleFileIsReadyToReadAtOnce() {
        add(uri("text.pdf"))
        work()
        val (id, document) = ready.single()
        assertEquals(library.entries!!.single().id, id)
        document.drawPage(0, 10, 10)
    }

    @Test
    fun severalFilesOnlyGoInTheList() {
        add(uri("text.pdf"), uri("two-pages.pdf"), uri("sample.md"))
        assertEquals(3, library.adding.size)
        work()
        assertEquals(3, library.entries!!.size)
        assertEquals(0, ready.size)
    }

    @Test
    fun theSameFileAgainIsTheSameDocument() {
        add(uri("text.pdf"))
        work()
        add(uri("text.pdf"))
        work()
        assertEquals(1, library.entries!!.size)
        assertEquals(ready[0].first, ready[1].first)
        assertEquals(1, folders())
    }

    @Test
    fun aFileThatIsAddedAgainIsReadyAtItsPlace() {
        add(uri("mixed-sizes.pdf"))
        work()
        val (id, document) = ready.single()
        shelf.setPlace(id, document.save(Place(2, 20f)), 0.6f)
        add(uri("mixed-sizes.pdf"))
        work()
        assertEquals(listOf(null, Place(2, 20f)), places)
        assertEquals(0.6f, library.entries!!.single().progress)
    }

    @Test
    fun aFileThatCannotBeOpenedLeavesNothingAndTheOthersGoOn() {
        add(uri("zero-pages.pdf"), uri("text.pdf"))
        work()
        assertEquals(listOf("no pages"), library.failures.map { it.why })
        assertEquals(1, library.entries!!.size)
        assertEquals(emptyList<Adding>(), library.adding)
        assertEquals(1, folders())
        library.forgetFailures()
        assertEquals(emptyList<Failure>(), library.failures)
    }

    @Test
    fun anotherAppMayRefuseTheFile() {
        // It may take back its permission, or crash.
        add(uri("secret") { throw SecurityException("no") })
        work()
        assertEquals("no", library.failures.single().why)
        assertEquals(0, folders())
    }

    @Test
    fun aFullDeviceIsNamedAsSuch() {
        add(uri("large") { throw IOException("write failed", ErrnoException("write", OsConstants.ENOSPC)) })
        work()
        assertEquals(app.getString(R.string.no_room), library.failures.single().why)
    }

    @Test
    fun aFileThatNeverArrivesDoesNotHoldUpTheNext() {
        add(uri("text.pdf"))
        work()
        add(uri("slow"))
        val slow = waiting.removeFirst()
        add(uri("two-pages.pdf"))
        work()
        assertEquals(2, library.entries!!.size)
        assertEquals(1, library.adding.size)
        slow.run()
    }

    @Test
    fun stoppingAFileStopsItsCopy() {
        var reads = 0
        val endless = uri("endless") {
            object : InputStream() {
                override fun read() = 0

                override fun read(to: ByteArray, from: Int, length: Int): Int {
                    if (++reads == 3) library.stop(library.adding.single())
                    check(reads < 10)
                    return length
                }
            }
        }
        add(endless)
        work()
        assertEquals(3, reads)
        assertEquals(emptyList<Adding>(), library.adding)
        assertEquals(emptyList<Failure>(), library.failures)
        assertEquals(0, folders())
    }

    @Test
    fun aFileThatIsStoppedBeforeItIsReadyIsNotOpened() {
        add(uri("text.pdf"))
        val file = library.adding.single()
        while (waiting.isNotEmpty()) waiting.removeFirst().run()
        library.stop(file)
        main()
        assertEquals(0, ready.size)
    }

    @Test
    fun theCopyStopsWithTheApp() {
        val store = ViewModelStore()
        store.put("library", library)
        work()
        add(uri("text.pdf"))
        store.clear()
        work()
        assertEquals(0, ready.size)
        assertEquals(0, folders())
    }

    @Test
    fun theLastReadIsFirst() {
        add(uri("text.pdf"))
        work()
        Thread.sleep(2)
        add(uri("two-pages.pdf"))
        work()
        val first = ready[0].first
        assertEquals(first, library.entries!!.last().id)
        Thread.sleep(2)
        library.read(first)
        work()
        assertEquals(first, library.entries!!.first().id)
    }

    @Test
    fun aRemovedDocumentIsGone() {
        add(uri("text.pdf"))
        work()
        library.remove(library.entries!!)
        work()
        assertEquals(emptyList<Entry>(), library.entries)
        assertEquals(0, folders())
    }

    @Test
    fun onlyARemovalThatFailsIsReported() {
        add(uri("text.pdf"))
        work()
        val entry = library.entries!!.single()
        shelf.remove(entry.id)
        // The document may well be open by then, and only the order suffers.
        library.read(entry.id)
        library.remove(listOf(entry))
        work()
        val failure = library.failures.single()
        assertEquals(entry.title to true, failure.name to failure.removing)
        assertEquals(emptyList<Entry>(), library.entries)
    }

    private fun list(contents: String, fromOtherApp: Boolean = true): String {
        val copy = shelf.begin()
        copy.file.writeText(contents)
        return copy.finish(contents, Origin(null, fromOtherApp = fromOtherApp))
    }

    @Test
    fun oneThatCannotBeRemovedDoesNotHoldUpTheOthers() {
        for (contents in listOf("a", "b", "c")) list(contents)
        library.update()
        work()
        val all = library.entries!!
        shelf.remove(all[1].id)
        library.remove(all)
        work()
        assertEquals(emptyList<Entry>(), library.entries)
        assertEquals(listOf("b"), library.failures.map { it.name })
    }

    @Test
    fun aDocumentIsMovedToTheOthers() {
        val id = list("a")
        library.keep(id)
        work()
        assertEquals(false, library.entries!!.single().fromOtherApp)
    }

    @Test
    fun aFileFromAnotherAppIsListedAsSuch() {
        var failed = 0
        library.add(listOf(uri("text.pdf")), screen, fromOtherApp = true, failed = { failed++ }) { _, document, _ ->
            document.close()
        }
        work()
        assertTrue(library.entries!!.single().fromOtherApp)
        assertEquals(0, failed)
        library.add(listOf(uri("not-a-pdf.txt") { throw IOException("gone") }), screen, true, { failed++ }) { _, _, _ -> }
        work()
        assertEquals(1, failed)
        assertEquals("gone", library.failures.single().why)
    }

    private val files by lazy { Robolectric.setupContentProvider(Files::class.java, "test") }

    /** Adds a file that then changes, and looks for the new version. */
    private fun changedFile(to: String = "mixed-sizes.pdf"): Uri {
        files.changed = 5
        var name = "two-pages.pdf"
        val uri = uri("a.pdf") { fixture(name).inputStream() }
        add(uri)
        work()
        name = to
        files.changed = 9
        library.look(ready.single().first)
        work()
        return uri
    }

    @Test
    fun aFileThatChangedIsFound() {
        changedFile()
        val id = ready.single().first
        assertEquals(Newer(id, 9), library.newer)
        library.passOver()
        assertNull(library.newer)
        work()
        library.look(id)
        work()
        assertNull("the reader said no to it", library.newer)
        files.changed = 10
        library.look(id)
        work()
        assertEquals(Newer(id, 10), library.newer)
    }

    @Test
    fun aFileThatIsTheSameOrCannotBeReachedIsNoNews() {
        files.changed = 5
        add(uri("two-pages.pdf"))
        work()
        val id = ready.single().first
        library.look(id)
        work()
        assertNull(library.newer)
        files.strict = true
        files.changed = 9
        library.look(id)
        work()
        assertNull(library.newer)
        assertEquals(emptyList<Failure>(), library.failures)
    }

    @Test
    fun aSlowAnswerForAnEarlierDocumentIsNoNews() {
        changedFile()
        library.look(ready.single().first)
        library.look("7")
        work()
        assertNull(library.newer)
    }

    @Test
    fun theNewVersionTakesThePlaceOfTheOldOne() {
        changedFile()
        val id = ready.single().first
        val pages = ready.single().second.pages.size
        val cover = library.cover(id)
        var new: Document? = null
        library.renew(screen, { throw AssertionError() }) { document, same ->
            new = document
            assertEquals(false, same)
        }
        assertNull(library.newer)
        assertEquals("it can be stopped", 1, library.adding.size)
        work()
        assertTrue(new!!.pages.size != pages)
        assertNotSame(cover, library.cover(id))
        assertEquals(fixture("mixed-sizes.pdf").length(), library.entries!!.single().bytes)
        assertTrue(about(), "file-changed = 9" in about())
        assertEquals(emptyList<Adding>(), library.adding)
        assertEquals(1, folders())
        library.look(id)
        work()
        assertNull(library.newer)
    }

    @Test
    fun aFileThatOnlyHasANewDateIsTheSame() {
        changedFile(to = "two-pages.pdf")
        var said: Boolean? = null
        library.renew(screen, { throw AssertionError() }) { document, same ->
            document.close()
            said = same
        }
        work()
        assertEquals(true, said)
    }

    @Test
    fun aNewVersionThatCannotBeOpenedLeavesTheOldOne() {
        changedFile()
        shadowOf(app.contentResolver).registerInputStreamSupplier(uri("a.pdf")) { throw IOException("gone") }
        var failed = 0
        library.renew(screen, { failed++ }) { _, _ -> throw AssertionError() }
        work()
        assertEquals(1, failed)
        assertEquals("gone", library.failures.single().why)
        assertTrue(fixture("two-pages.pdf").readBytes().contentEquals(shelf.file(ready.single().first).readBytes()))
        assertEquals(1, folders())
    }

    private fun kept() = app.contentResolver.persistedUriPermissions.map { it.uri }

    @Test
    fun theAppKeepsItsAccessToAFileAsLongAsItHasTheDocument() {
        files
        val picked = uri("two-pages.pdf")
        val sent = uri("text.pdf")
        add(picked)
        library.add(listOf(sent), screen, fromOtherApp = true) { _, document, _ -> document.close() }
        work()
        assertEquals("another app gives none", listOf(picked), kept())
        library.remove(library.entries!!.filter { it.fromOtherApp })
        work()
        assertEquals(listOf(picked), kept())
        library.remove(library.entries!!)
        work()
        assertEquals(emptyList<Uri>(), kept())
    }

    @Test
    fun aChangeDuringTheCopyIsStillNews() {
        files.changed = 5
        add(uri("two-pages.pdf") {
            files.changed = 9
            fixture("two-pages.pdf").inputStream()
        })
        work()
        assertTrue(about(), "file-changed = 5" in about())
    }

    @Test
    fun veryManyFilesAreNotCopiedAllAtOnce() {
        library
        work()
        add(*Array(50) { uri("$it.pdf") { fixture("text.pdf").inputStream() } })
        assertEquals(50, library.adding.size)
        assertTrue("${waiting.size}", waiting.size <= 8)
        work()
        assertEquals(emptyList<Adding>(), library.adding)
    }

    @Test
    fun aNewVersionThatIsNoDocumentLeavesTheOldOne() {
        changedFile(to = "zero-pages.pdf")
        var failed = 0
        library.renew(screen, { failed++ }) { _, _ -> throw AssertionError() }
        work()
        assertEquals(1, failed)
        assertEquals("no pages", library.failures.single().why)
        assertTrue(fixture("two-pages.pdf").readBytes().contentEquals(shelf.file(ready.single().first).readBytes()))
    }

    @Test
    fun removingADocumentStopsItsNewVersion() {
        changedFile()
        library.renew(screen, { throw AssertionError() }) { _, _ -> throw AssertionError() }
        val renewing = waiting.removeFirst()
        library.remove(library.entries!!)
        assertEquals(emptyList<Adding>(), library.adding)
        work()
        renewing.run()
        work()
        assertEquals(emptyList<Failure>(), library.failures)
        assertEquals(0, folders())
    }

    @Test
    fun aNewVersionOnItsWayIsNotOfferedAgain() {
        changedFile()
        library.renew(screen, {}) { document, _ -> document.close() }
        val renewing = waiting.removeFirst()
        library.look(ready.single().first)
        work()
        assertNull(library.newer)
        renewing.run()
        work()
    }
}
