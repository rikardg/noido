package io.github.rikardg.noido

import android.content.Intent
import android.net.Uri
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * On the oldest Android that noido runs on. A class of its own: a process
 * can load the Rust library for one Android only.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28])
class OldestAndroidTest {
    @Test
    fun aFileFromAnotherAppIsOpened() {
        setUpBitmaps()
        val uri = Uri.parse("content://mail/text.pdf")
        shadowOf(RuntimeEnvironment.getApplication().contentResolver)
            .registerInputStreamSupplier(uri) { fixture("text.pdf").inputStream() }
        val intent = Intent(Intent.ACTION_VIEW, uri)
        val activity = Robolectric.buildActivity(MainActivity::class.java, intent).setup().get()
        val opened = ViewModelProvider(activity)[Opened::class.java]
        val end = System.nanoTime() + 30_000_000_000
        while (opened.showing !is Showing.Pages && System.nanoTime() < end) {
            Thread.sleep(5)
            shadowOf(Looper.getMainLooper()).idle()
        }
        assertTrue("${opened.showing}", opened.showing is Showing.Pages)
    }
}
