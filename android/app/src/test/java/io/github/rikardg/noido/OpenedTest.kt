package io.github.rikardg.noido

import android.app.Application
import android.os.Looper
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModelStore
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
    private var state = SavedStateHandle()
    private var lefts = 0
    private var broken = false

    /** What waits for the thread that saves. */
    private val places = ArrayDeque<Runnable>()
    private val opened by lazy { app() }

    /** The app, as Android makes it with [state]. */
    private fun app() = Opened(app, state, { if (broken) throw IOException("full") else shelf }, { waiting += it }, { places += it }).apply {
        onLeft = { lefts++ }
    }

    private fun main(seconds: Long = 0) = shadowOf(Looper.getMainLooper()).idleFor(seconds, TimeUnit.SECONDS)
    private val screen = ScreenSize(80.0, 160.0)

    @Before
    fun bitmaps() = setUpBitmaps()

    private fun entry(name: String): Entry {
        val copy = shelf.begin()
        fixture(name).copyTo(copy.file)
        return Entry(copy.finish(null, Origin(name)), name, 1, 1)
    }

    private fun work() {
        while (waiting.isNotEmpty() || places.isNotEmpty()) {
            while (waiting.isNotEmpty()) waiting.removeFirst().run()
            while (places.isNotEmpty()) places.removeFirst().run()
        }
        main()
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
        opened.moved(Place(1, 50f), 0.5f)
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
        opened.moved(Place(1, 50f), 0.5f)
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
        opened.show("1", document, Kept(null, Ways(Way.Scroll)))
        assertSame(document, document())
        assertEquals(Place(0, 0f), opened.place)
    }

    @Test
    fun aDocumentThatWasJustAddedDoesNotTakeTheReaderAway() {
        open("text.pdf")
        val reading = opened.showing
        val added = Document.open(fixture("two-pages.pdf"), screen)
        opened.show("99", added, Kept(null, Ways(Way.Scroll)))
        assertSame(reading, opened.showing)
        assertClosed(added)
    }

    @Test
    fun theOpenDocumentAddedAgainIsAtItsPlace() {
        val entry = open("text.pdf")
        val first = document()
        opened.moved(Place(1, 50f), 0.5f)
        opened.leave()
        val again = Document.open(fixture("text.pdf"), screen)
        opened.show(entry.id, again, Kept(null, Ways(Way.Scroll)))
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

    private fun saved(entry: Entry): Place? {
        while (places.isNotEmpty()) places.removeFirst().run()
        return Document.open(shelf.file(entry.id), screen).use { document ->
            shelf.place(entry.id)?.let(document::find)
        }
    }

    @Test
    fun thePlaceIsSavedASecondAfterTheLastMove() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(1, 10f), 0.2f)
        main(seconds = 0)
        assertNull(saved(entry))
        opened.moved(Place(2, 20f), 0.6f)
        main(seconds = 1)
        assertEquals(Place(2, 20f), saved(entry))
        assertEquals(0.6f, shelf.entries().single().progress)
    }

    @Test
    fun aDocumentThatWasOnlyLookedAtHasNoPlace() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(0, 0f), 0f)
        main(seconds = 1)
        opened.leave()
        assertNull(saved(entry))
    }

    @Test
    fun aPlaceIsWrittenOnce() {
        open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        main(seconds = 1)
        assertEquals(1, places.size)
        work()
        opened.moved(Place(2, 20f), 0.6f)
        main(seconds = 1)
        assertEquals(0, places.size)
    }

    @Test
    fun leavingSavesAtOnceAndThenTellsTheList() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        opened.leave()
        assertEquals(0, lefts)
        assertEquals(Place(2, 20f), saved(entry))
        main()
        assertEquals(1, lefts)
    }

    @Test
    fun anAppThatGoesToTheBackgroundSavesAtOnce() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        opened.save()
        assertEquals(Place(2, 20f), saved(entry))
    }

    @Test
    fun theAppThatEndsSavesAtOnce() {
        val store = ViewModelStore()
        store.put("opened", opened)
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        store.clear()
        assertEquals(Place(2, 20f), saved(entry))
    }

    @Test
    fun aDocumentOpensWhereItWasLeft() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        opened.leave()
        open("text.pdf")
        assertEquals(Place(0, 0f), opened.place)
        opened.leave()
        opened.open(entry, screen)
        work()
        assertEquals(Place(2, 20f), opened.place)
        // It is there already.
        opened.moved(Place(2, 20f), 0.6f)
        main(seconds = 1)
        assertEquals(0, places.size)
    }

    @Test
    fun aPlaceThatMakesNoSenseIsTheStart() {
        val entry = entry("mixed-sizes.pdf")
        shelf.setPlace(entry.id, "nowhere", 0.5f)
        opened.open(entry, screen)
        work()
        assertEquals(4, document().pages.size)
        assertEquals(Place(0, 0f), opened.place)
    }

    @Test
    fun aDocumentThatWasAddedAgainIsShownAtItsPlace() {
        opened.show("1", Document.open(fixture("mixed-sizes.pdf"), screen), Kept(Place(2, 20f), Ways(Way.Turn)))
        assertEquals(Place(2, 20f), opened.place)
        assertEquals(Way.Turn, opened.ways.upright)
    }

    @Test
    fun aRemovedDocumentIsNotSavedAnyMore() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        opened.forget(entry.id)
        main(seconds = 1)
        // Only that the list is shown.
        assertEquals(1, places.size)
        assertNull(saved(entry))
    }

    @Test
    fun anAppThatAndroidClosedShowsTheDocumentAgain() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        opened.save()
        work()
        val again = app()
        again.restore(screen)
        assertEquals(Showing.Opening(entry.id), again.showing)
        work()
        assertTrue(again.showing is Showing.Pages)
        assertEquals(Place(2, 20f), again.place)
    }

    @Test
    fun anAppThatAndroidClosedInTheListShowsTheList() {
        open("mixed-sizes.pdf")
        opened.leave()
        work()
        val again = app()
        again.restore(screen)
        assertEquals(Showing.List, again.showing)
    }

    @Test
    fun aTurnedDeviceOpensNothingAgain() {
        open("mixed-sizes.pdf")
        val showing = opened.showing
        opened.restore(screen)
        assertSame(showing, opened.showing)
    }

    @Test
    fun aDocumentThatIsGoneIsNotTriedForEver() {
        val entry = open("mixed-sizes.pdf")
        shelf.remove(entry.id)
        val again = app()
        again.restore(screen)
        work()
        assertEquals("mixed-sizes.pdf", again.failure!!.name)
        val third = app()
        third.restore(screen)
        assertEquals(Showing.List, third.showing)
    }

    @Test
    fun aPlaceThatIsStillBeingSavedIsFound() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        opened.leave()
        val other = entry("text.pdf")
        opened.open(other, screen)
        opened.open(entry, screen)
        // The files are read before the slow disk has written the place.
        while (waiting.isNotEmpty()) waiting.removeFirst().run()
        work()
        assertEquals(Place(2, 20f), opened.place)
    }

    @Test
    fun aPlaceThatCouldNotBeSavedIsTriedAgain() {
        val entry = open("mixed-sizes.pdf")
        opened.moved(Place(2, 20f), 0.6f)
        broken = true
        main(seconds = 1)
        work()
        broken = false
        opened.leave()
        assertEquals(Place(2, 20f), saved(entry))
    }

    @Test
    fun theSizeOfTheScreenStaysWhenAndroidClosesTheApp() {
        assertNull(opened.screen)
        val withCutout = ScreenSize(80.0, 160.0, 5.5, 0.0)
        opened.screen = withCutout
        assertEquals(withCutout, app().screen)
    }

    @Test
    fun aDocumentWithoutAKnownNameFailsWithoutOne() {
        opened.show("1", Document.open(fixture("text.pdf"), screen), Kept(null, Ways(Way.Scroll)))
        val again = app()
        again.restore(screen)
        work()
        assertNull(again.failure!!.name)
    }

    @Test
    fun aDocumentIsTurnedOrScrolledByItsKind() {
        open("comic.cbz")
        assertEquals(Way.Turn, opened.ways.upright)
        opened.leave()
        open("text.pdf")
        assertEquals(Way.Scroll, opened.ways.upright)
    }

    @Test
    fun theChoiceBetweenTurningAndScrollingIsKept() {
        val entry = open("text.pdf")
        opened.choose(Ways(Way.Turn))
        assertEquals(Way.Turn, opened.ways.upright)
        opened.leave()
        open("two-pages.pdf")
        assertEquals(Way.Scroll, opened.ways.upright)
        opened.leave()
        opened.open(entry, screen)
        work()
        assertEquals(Way.Turn, opened.ways.upright)
        assertEquals(true, shelf.turning(entry.id))
    }

    @Test
    fun theZoomIsKeptForEachDocument() {
        val entry = open("text.pdf")
        assertEquals(Zooms(), opened.zooms)
        opened.zoomed(Zooms(1.5f, 0f))
        assertEquals(Zooms(1.5f, 0f), opened.zooms)
        // Once the reader rests, also if the place is the same.
        assertNull(shelf.zooms(entry.id))
        main(seconds = 2)
        work()
        assertEquals(Zooms(1.5f, 0f), shelf.zooms(entry.id))
        opened.leave()
        open("two-pages.pdf")
        assertEquals(Zooms(), opened.zooms)
        opened.leave()
        opened.open(entry, screen)
        work()
        assertEquals(Zooms(1.5f, 0f), opened.zooms)
    }

    @Test
    fun aZoomThatCouldNotBeSavedIsTriedAgain() {
        val entry = open("text.pdf")
        opened.zoomed(Zooms(1.5f, 0f))
        broken = true
        opened.save()
        work()
        broken = false
        opened.save()
        work()
        assertEquals(Zooms(1.5f, 0f), shelf.zooms(entry.id))
    }

    @Test
    fun aDocumentIsTurnedAlsoWhenThatCannotBeSaved() {
        open("text.pdf")
        broken = true
        opened.choose(Ways(Way.Turn))
        work()
        assertEquals(Way.Turn, opened.ways.upright)
    }

    @Test
    fun whatIsKeptOfADocumentIsFoundOnTheShelf() {
        val entry = entry("comic.cbz")
        Document.open(shelf.file(entry.id), screen).use { document ->
            assertEquals(Kept(null, Ways(Way.Turn)), kept({ shelf }, entry.id, document))
            shelf.setPlace(entry.id, document.save(Place(2, 0f)), 0.5f)
            shelf.setTurning(entry.id, false)
            shelf.setZooms(entry.id, Zooms(1.5f, 0f))
            assertEquals(Kept(Place(2, 0f), Ways(Way.Scroll), Zooms(1.5f, 0f)), kept({ shelf }, entry.id, document))
            assertEquals(Kept(null, Ways(Way.Turn)), kept({ throw IOException("full") }, entry.id, document))
        }
    }

    @Test
    fun theTapAreasAreShownUntilTheReaderHasSeenThem() {
        val comic = open("comic.cbz")
        assertTrue(opened.hint)
        // Not seen yet.
        val second = app()
        second.open(comic, screen)
        work()
        assertTrue(second.hint)
        second.hintSeen()
        assertFalse(second.hint)
        val third = app()
        third.open(comic, screen)
        work()
        assertFalse(third.hint)
    }

    @Test
    fun theChoicesForTwoPagesAreKept() {
        val entry = open("text.pdf")
        opened.choose(Ways(Way.Scroll, Way.TwoPages))
        assertNull("not chosen", shelf.turning(entry.id))
        assertNull("not chosen", shelf.firstAlone(entry.id))
        opened.choose(Ways(Way.Scroll, Way.TwoPages, firstAlone = false))
        opened.leave()
        open("two-pages.pdf")
        assertEquals(Ways(Way.Scroll), opened.ways)
        opened.leave()
        opened.open(entry, screen)
        work()
        assertEquals(Ways(Way.Scroll, Way.TwoPages, firstAlone = false), opened.ways)
    }

    @Test
    fun thePageThatIsReadIsKeptWhileTheDeviceIsTurned() {
        open("mixed-sizes.pdf")
        assertEquals(0, opened.read)
        opened.moved(Place(1, 700f), 0.5f, read = 2)
        assertEquals(2, opened.read)
    }

    @Test
    fun aFileFromAnotherAppTakesThePlaceOfTheOpenDocument() {
        open("mixed-sizes.pdf")
        val before = document()
        opened.moved(Place(2, 40f), 0.5f)
        val arriving = opened.expect()
        assertEquals(Showing.Opening(null), opened.showing)
        val document = Document.open(fixture("text.pdf"), screen)
        arriving.show("99", document, Kept(Place(1, 0f), Ways(Way.Turn)))
        work()
        assertSame(document, document())
        assertEquals(Place(1, 0f), opened.place)
        assertClosed(before)
        assertEquals("the place in the other is saved", 0.5f, shelf.entries().single().progress)
    }

    @Test
    fun aFileThatIsOpenAlreadyIsShownWhereTheReaderIs() {
        val entry = open("mixed-sizes.pdf")
        val before = document()
        opened.moved(Place(2, 40f), 0.5f)
        val again = Document.open(fixture("mixed-sizes.pdf"), screen)
        opened.expect().show(entry.id, again, Kept(null, Ways(Way.Scroll)))
        assertSame(before, document())
        assertEquals(Place(2, 40f), opened.place)
        assertClosed(again)
    }

    @Test
    fun aFileIsNotShownOnceTheReaderWentOn() {
        val arriving = opened.expect()
        opened.leave()
        val document = Document.open(fixture("text.pdf"), screen)
        arriving.show("99", document, Kept(null, Ways(Way.Scroll)))
        assertEquals(Showing.List, opened.showing)
        assertClosed(document)
        val late = opened.expect()
        open("mixed-sizes.pdf")
        late.fail()
        assertTrue(opened.showing is Showing.Pages)
    }

    @Test
    fun itIsKnownWhetherAnotherAppSentTheDocument() {
        assertFalse(opened.fromOtherApp)
        val arriving = opened.expect()
        assertTrue(opened.fromOtherApp)
        val document = Document.open(fixture("text.pdf"), screen)
        arriving.show("99", document, kept({ shelf }, "99", document))
        assertTrue(opened.fromOtherApp)
        assertTrue("also after Android closed the app", app().fromOtherApp)
        opened.leave()
        assertFalse(opened.fromOtherApp)
        opened.expect()
        open("mixed-sizes.pdf")
        assertFalse(opened.fromOtherApp)
    }

    @Test
    fun aRestoredDocumentStillComesFromTheOtherApp() {
        val entry = entry("text.pdf")
        val document = Document.open(fixture("text.pdf"), screen)
        opened.expect().show(entry.id, document, kept({ shelf }, entry.id, document))
        val again = app()
        again.restore(screen)
        assertEquals(Showing.Opening(entry.id), again.showing)
        assertTrue(again.fromOtherApp)
    }

    @Test
    fun aFileThatFailsLeadsToTheList() {
        opened.expect().fail()
        assertEquals(Showing.List, opened.showing)
    }

    @Test
    fun aNewVersionIsShownAtThePlaceInTheOldOne() {
        val entry = open("mixed-sizes.pdf")
        val before = document()
        opened.moved(Place(2, 40f), 0.5f)
        opened.choose(Ways(Way.Turn))
        opened.zoomed(Zooms(1.5f, 0f))
        val renewing = opened.renew()!!
        assertEquals(Showing.Opening(entry.id), opened.showing)
        val new = Document.open(fixture("outline.pdf"), screen)
        renewing.show(new)
        assertSame(new, document())
        assertEquals(Place(2, 40f), opened.place)
        assertEquals(Way.Turn, opened.ways.upright)
        assertEquals(Zooms(1.5f, 0f), opened.zooms)
        assertClosed(before)
    }

    @Test
    fun aNewVersionKeepsTheZoomAlsoWhenTheOldOneWasClosed() {
        val entry = open("mixed-sizes.pdf")
        opened.zoomed(Zooms(1.5f, 0f))
        val renewing = opened.renew()!!
        opened.leave()
        open("text.pdf")
        opened.leave()
        // It is about to be opened again when the new version is there.
        opened.open(entry, screen)
        renewing.show(Document.open(fixture("outline.pdf"), screen))
        assertEquals(entry.id, (opened.showing as Showing.Pages).id)
        assertEquals(Zooms(1.5f, 0f), opened.zooms)
        work()
    }

    @Test
    fun withoutANewVersionTheOldOneIsShownAgain() {
        open("mixed-sizes.pdf")
        val before = document()
        opened.moved(Place(2, 40f), 0.5f)
        val late = opened.renew()!!
        opened.leave()
        late.fail()
        assertEquals("the reader went to the list", Showing.List, opened.showing)
        opened.open(shelf.entries().single(), screen)
        opened.renew()!!.fail()
        assertSame(before, document())
        assertEquals(Place(2, 40f), opened.place)
    }

    @Test
    fun theOldVersionStaysOpenUntilTheNewOneIsThere() {
        open("mixed-sizes.pdf")
        val before = document()
        opened.moved(Place(2, 40f), 0.5f)
        val failing = opened.renew()!!
        // Android asks for memory while another app is in front.
        opened.release()
        failing.fail()
        before.drawPage(0, 10, 10)
        val renewing = opened.renew()!!
        opened.release()
        renewing.show(Document.open(fixture("outline.pdf"), screen))
        assertEquals(Place(2, 40f), opened.place)
        opened.leave()
        val shown = opened.renew()
        assertNull("nothing is shown", shown)
    }

    @Test
    fun aReaderWhoLeftFindsTheNewVersionLater() {
        val entry = open("mixed-sizes.pdf")
        val before = document()
        val renewing = opened.renew()!!
        opened.leave()
        val new = Document.open(fixture("outline.pdf"), screen)
        renewing.show(new)
        assertEquals(Showing.List, opened.showing)
        assertClosed(new)
        assertClosed(before)
        opened.open(entry, screen)
        assertTrue(opened.showing is Showing.Opening)
    }

    @Test
    fun aReaderWhoWentBackIntoTheOldVersionGetsTheNewOne() {
        val entry = open("mixed-sizes.pdf")
        val before = document()
        val renewing = opened.renew()!!
        opened.leave()
        opened.open(entry, screen)
        assertSame(before, document())
        opened.moved(Place(2, 40f), 0.5f)
        val new = Document.open(fixture("outline.pdf"), screen)
        renewing.show(new)
        assertSame(new, document())
        assertEquals(Place(2, 40f), opened.place)
        assertClosed(before)
    }

    @Test
    fun aNewVersionIsNotShownOverAnotherDocument() {
        open("mixed-sizes.pdf")
        val renewing = opened.renew()!!
        opened.leave()
        open("text.pdf")
        val other = document()
        val new = Document.open(fixture("outline.pdf"), screen)
        renewing.show(new)
        assertSame(other, document())
        assertClosed(new)
    }
}
