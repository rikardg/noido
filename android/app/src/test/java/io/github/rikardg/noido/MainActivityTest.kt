package io.github.rikardg.noido

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Looper
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

@RunWith(RobolectricTestRunner::class)
class MainActivityTest {
    @Before
    fun setUp() {
        setUpBitmaps()
        // AndroidX keeps the app of the first test, and with it its documents.
        val factory = ViewModelProvider.AndroidViewModelFactory::class.java
        factory.declaredFields.single { it.type == factory }.apply { isAccessible = true }.set(null, null)
    }

    private fun showing(activity: MainActivity) = ViewModelProvider(activity)[Opened::class.java]

    /** Waits for other threads; the time only guards against a hang. */
    private fun waitUntil(met: () -> Boolean) {
        val end = System.nanoTime() + 30_000_000_000
        while (!met() && System.nanoTime() < end) {
            Thread.sleep(5)
            shadowOf(Looper.getMainLooper()).idle()
        }
        assertTrue("it never came", met())
    }

    private fun library(activity: MainActivity) = ViewModelProvider(activity)[Library::class.java]

    /** Adds a document and shows it. */
    private fun add(activity: MainActivity) {
        val uri = Uri.parse("content://test/text.pdf")
        shadowOf(RuntimeEnvironment.getApplication().contentResolver)
            .registerInputStreamSupplier(uri) { fixture("mixed-sizes.pdf").inputStream() }
        library(activity).add(listOf(uri), ScreenSize(80.0, 160.0), ready = showing(activity)::show)
        waitUntil { showing(activity).showing is Showing.Pages }
    }

    @Test
    fun thePlaceIsSavedWhenTheAppLeavesTheScreen() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            scenario.onActivity { activity ->
                add(activity)
                showing(activity).moved(Place(2, 40f), 0.5f)
            }
            scenario.moveToState(Lifecycle.State.CREATED)
            scenario.onActivity { activity ->
                val shelf = (activity.application as Noido).shelf
                waitUntil { shelf.entries().single().progress == 0.5f }
                assertNotNull(showing(activity).screen)
            }
        }
    }

    @Test
    fun theListKnowsTheProgressAfterLeaving() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            scenario.onActivity { activity ->
                add(activity)
                // The list is read once after adding, which isn't what counts here.
                waitUntil { library(activity).entries?.size == 1 && library(activity).adding.isEmpty() }
                showing(activity).moved(Place(2, 40f), 0.25f)
                showing(activity).leave()
                waitUntil { library(activity).entries?.singleOrNull()?.progress == 0.25f }
            }
        }
    }

    @Test
    fun anActivityThatIsMadeAgainShowsTheDocument() {
        val shelf = (RuntimeEnvironment.getApplication() as Noido).shelf
        val copy = shelf.begin()
        fixture("mixed-sizes.pdf").copyTo(copy.file)
        val id = copy.finish(null, Origin("a.pdf"))
        val first = Robolectric.buildActivity(MainActivity::class.java).setup()
        showing(first.get()).open(shelf.entries().single(), ScreenSize(80.0, 160.0))
        waitUntil { showing(first.get()).showing is Showing.Pages }
        val state = Bundle()
        first.pause().stop().saveInstanceState(state).destroy()
        // Not turned, but closed by Android: nothing but the state is left.
        val again = Robolectric.buildActivity(MainActivity::class.java).setup(state)
        waitUntil { showing(again.get()).showing is Showing.Pages }
        assertEquals(id, (showing(again.get()).showing as Showing.Pages).id)
    }

    @Test
    fun aTurnedDeviceKeepsTheDocumentAndThePlace() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            lateinit var before: Showing
            scenario.onActivity { activity ->
                add(activity)
                val opened = showing(activity)
                before = opened.showing
                opened.moved(Place(2, 40f), 0.5f)
            }
            RuntimeEnvironment.setQualifiers("+land")
            scenario.recreate()
            scenario.onActivity { activity ->
                shadowOf(Looper.getMainLooper()).idle()
                assertSame(before, showing(activity).showing)
                assertEquals(Place(2, 40f), showing(activity).place)
                (before as Showing.Pages).document.drawPage(0, 10, 10)
            }
        }
    }

    private fun file(name: String): Uri {
        val uri = Uri.parse("content://mail/$name")
        shadowOf(RuntimeEnvironment.getApplication().contentResolver)
            .registerInputStreamSupplier(uri) { fixture(name).inputStream() }
        return uri
    }

    private fun view(name: String) = Intent(Intent.ACTION_VIEW, file(name))

    @Test
    fun aFileFromAnotherAppIsOpenedOnce() {
        val state = Bundle()
        val first = Robolectric.buildActivity(MainActivity::class.java, view("text.pdf")).setup()
        waitUntil { showing(first.get()).showing is Showing.Pages }
        waitUntil { library(first.get()).entries?.singleOrNull()?.fromOtherApp == true }
        showing(first.get()).leave()
        first.pause().stop().saveInstanceState(state).destroy()
        // Android gives the same intent again.
        val again = Robolectric.buildActivity(MainActivity::class.java, view("text.pdf")).setup(state)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(Showing.List, showing(again.get()).showing)
        assertEquals(0, library(again.get()).adding.size)
    }

    @Test
    fun aFileComesWhileAnotherDocumentIsOpen() {
        val activity = Robolectric.buildActivity(MainActivity::class.java).setup()
        add(activity.get())
        val before = showing(activity.get()).showing
        activity.newIntent(view("text.pdf"))
        waitUntil { showing(activity.get()).showing.let { it is Showing.Pages && it != before } }
        // Starting noido again brings nothing new.
        val now = showing(activity.get()).showing
        activity.newIntent(Intent(Intent.ACTION_MAIN))
        assertSame(now, showing(activity.get()).showing)
    }

    @Test
    fun backFromAFileOfAnotherAppLeadsToThatApp() {
        val activity = Robolectric.buildActivity(MainActivity::class.java, view("text.pdf")).setup()
        waitUntil { showing(activity.get()).showing is Showing.Pages }
        activity.get().back()
        assertTrue(shadowOf(activity.get()).isTaskMovedToBack)
        // The list isn't seen on the way out.
        assertTrue(showing(activity.get()).showing is Showing.Pages)
        activity.pause().stop()
        assertEquals(Showing.List, showing(activity.get()).showing)
    }

    @Test
    fun aReaderWhoComesRightBackKeepsTheDocument() {
        val activity = Robolectric.buildActivity(MainActivity::class.java, view("text.pdf")).setup()
        waitUntil { showing(activity.get()).showing is Showing.Pages }
        activity.get().back()
        // Android can wait with the stop until the other app is there.
        activity.pause().resume()
        activity.pause().stop()
        assertTrue(showing(activity.get()).showing is Showing.Pages)
    }

    @Test
    fun onASplitScreenBackLeavesTheScreenToTheOtherApp() {
        val activity = Robolectric.buildActivity(MainActivity::class.java, view("mixed-sizes.pdf")).setup()
        waitUntil { showing(activity.get()).showing is Showing.Pages }
        showing(activity.get()).moved(Place(2, 40f), 0.5f)
        shadowOf(activity.get()).setInMultiWindowMode(true)
        activity.get().back()
        assertTrue(activity.get().isFinishing)
        val shelf = (activity.get().application as Noido).shelf
        activity.pause().stop().destroy()
        waitUntil { shelf.entries().single().progress == 0.5f }
    }

    @Test
    fun onASplitScreenBackFromADocumentOfNoidoLeadsToTheList() {
        val activity = Robolectric.buildActivity(MainActivity::class.java).setup()
        add(activity.get())
        shadowOf(activity.get()).setInMultiWindowMode(true)
        activity.get().back()
        assertFalse(activity.get().isFinishing)
        assertEquals(Showing.List, showing(activity.get()).showing)
    }

    @Test
    fun aSecondFileComesWhileTheReaderLeavesTheFirst() {
        val activity = Robolectric.buildActivity(MainActivity::class.java, view("text.pdf")).setup()
        waitUntil { showing(activity.get()).showing is Showing.Pages }
        activity.get().back()
        activity.pause().newIntent(view("two-pages.pdf"))
        activity.stop()
        waitUntil { showing(activity.get()).showing is Showing.Pages }
        assertEquals(2, (showing(activity.get()).showing as Showing.Pages).document.pages.size)
    }

    @Test
    fun backLeadsToTheOtherAppWhileItsFileIsOpened() {
        val activity = Robolectric.buildActivity(MainActivity::class.java).setup()
        val gate = java.util.concurrent.CountDownLatch(1)
        val slow = Uri.parse("content://mail/slow")
        shadowOf(RuntimeEnvironment.getApplication().contentResolver).registerInputStreamSupplier(slow) {
            gate.await()
            fixture("text.pdf").inputStream()
        }
        activity.newIntent(Intent(Intent.ACTION_VIEW, slow))
        activity.get().back()
        gate.countDown()
        assertTrue(shadowOf(activity.get()).isTaskMovedToBack)
        activity.pause().stop()
        waitUntil { library(activity.get()).entries?.size == 1 && library(activity.get()).adding.isEmpty() }
        assertEquals(Showing.List, showing(activity.get()).showing)
    }

    @Test
    fun backLeadsToTheListOnceNoidoWasStartedByItself() {
        val activity = Robolectric.buildActivity(MainActivity::class.java, view("text.pdf")).setup()
        waitUntil { showing(activity.get()).showing is Showing.Pages }
        activity.newIntent(Intent(Intent.ACTION_MAIN))
        activity.get().back()
        assertFalse(shadowOf(activity.get()).isTaskMovedToBack)
        assertEquals(Showing.List, showing(activity.get()).showing)
    }

    @Test
    fun severalFilesGoToTheList() {
        val files = arrayListOf(file("text.pdf"), file("two-pages.pdf"))
        val intent = Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, files)
        val activity = Robolectric.buildActivity(MainActivity::class.java).setup()
        add(activity.get())
        activity.newIntent(intent)
        assertEquals(Showing.List, showing(activity.get()).showing)
        waitUntil { library(activity.get()).entries?.count { it.fromOtherApp } == 2 }
        assertEquals(Showing.List, showing(activity.get()).showing)
    }

    @Test
    fun somethingThatIsNoFileIsSaidInTheList() {
        val intent = Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_TEXT, "words")
        val activity = Robolectric.buildActivity(MainActivity::class.java, intent).setup()
        assertEquals(Showing.List, showing(activity.get()).showing)
        assertEquals(1, library(activity.get()).failures.size)
    }

    @Test
    fun theNewVersionOfAFileIsOfferedAndOpened() {
        val files = Robolectric.setupContentProvider(LibraryTest.Files::class.java, "mail")
        files.changed = 5
        val uri = Uri.parse("content://mail/a.pdf")
        var name = "two-pages.pdf"
        shadowOf(RuntimeEnvironment.getApplication().contentResolver)
            .registerInputStreamSupplier(uri) { fixture(name).inputStream() }
        val activity = Robolectric.buildActivity(MainActivity::class.java, Intent(Intent.ACTION_VIEW, uri)).setup().get()
        waitUntil { showing(activity).showing is Showing.Pages }
        showing(activity).leave()
        waitUntil { library(activity).entries?.size == 1 }
        name = "mixed-sizes.pdf"
        files.changed = 9
        activity.actions.open(library(activity).entries!!.single())
        waitUntil { activity.newVersion() != null }
        val offer = activity.newVersion()!!
        // Not over another document.
        showing(activity).leave()
        add(activity)
        assertEquals(null, activity.newVersion())
        showing(activity).leave()
        activity.actions.open(library(activity).entries!!.single { it.fromOtherApp })
        waitUntil { activity.newVersion() != null }
        offer.open()
        waitUntil { (showing(activity).showing as? Showing.Pages)?.document?.pages?.size == 4 }
        assertEquals(null, activity.newVersion())
    }

    @Test
    fun aFileThatWasOnItsWayWhenAndroidClosedTheAppIsOpened() {
        val state = Bundle()
        val first = Robolectric.buildActivity(MainActivity::class.java).setup()
        val never = Uri.parse("content://mail/never")
        val gate = java.util.concurrent.CountDownLatch(1)
        shadowOf(RuntimeEnvironment.getApplication().contentResolver).registerInputStreamSupplier(never) {
            gate.await()
            fixture("text.pdf").inputStream()
        }
        val intent = Intent(Intent.ACTION_VIEW, never)
        first.newIntent(intent)
        assertEquals(Showing.Opening(null), showing(first.get()).showing)
        first.pause().stop().saveInstanceState(state).destroy()
        gate.countDown()
        assertEquals("Android gives it to the next one", intent, first.get().intent)
        val again = Robolectric.buildActivity(MainActivity::class.java, intent).setup(state)
        waitUntil { showing(again.get()).showing is Showing.Pages }
    }
}
