package io.github.rikardg.noido

import android.net.Uri
import android.os.Bundle
import android.os.Looper
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import org.junit.Assert.assertEquals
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
        library(activity).add(listOf(uri), ScreenSize(80.0, 160.0), showing(activity)::show)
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
}
