package io.github.rikardg.noido

import android.net.Uri
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

@RunWith(RobolectricTestRunner::class)
class MainActivityTest {
    @Before
    fun setUp() = setUpBitmaps()

    private fun showing(activity: MainActivity) = ViewModelProvider(activity)[Opened::class.java]

    @Test
    fun aTurnedDeviceKeepsTheDocumentAndThePlace() {
        val uri = Uri.parse("content://test/text.pdf")
        shadowOf(RuntimeEnvironment.getApplication().contentResolver)
            .registerInputStreamSupplier(uri) { fixture("mixed-sizes.pdf").inputStream() }
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            lateinit var before: Showing
            scenario.onActivity { activity ->
                val opened = showing(activity)
                ViewModelProvider(activity)[Library::class.java]
                    .add(listOf(uri), ScreenSize(80.0, 160.0), opened::show)
                // Added on another thread; the time only guards against a hang.
                val end = System.nanoTime() + 30_000_000_000
                while (opened.showing !is Showing.Pages && System.nanoTime() < end) {
                    Thread.sleep(5)
                    shadowOf(Looper.getMainLooper()).idle()
                }
                before = opened.showing
                assertTrue("$before", before is Showing.Pages)
                opened.place = Place(2, 40f)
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
