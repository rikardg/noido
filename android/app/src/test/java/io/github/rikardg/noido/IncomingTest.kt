package io.github.rikardg.noido

import android.content.Intent
import android.net.Uri
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class IncomingTest {
    private val one = Uri.parse("content://mail/1")
    private val two = Uri.parse("content://mail/2")

    @Test
    fun aFileThatIsOpenedWithNoido() =
        assertEquals(listOf(one), filesIn(Intent(Intent.ACTION_VIEW).setDataAndType(one, "application/pdf")))

    @Test
    fun filesThatAreShared() {
        assertEquals(listOf(one), filesIn(Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, one)))
        val several = arrayListOf(one, two, one)
        val intent = Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, several)
        assertEquals(listOf(one, two), filesIn(intent))
    }

    @Test
    fun startingNoidoBringsNoFiles() {
        assertEquals(null, filesIn(Intent(Intent.ACTION_MAIN)))
        assertEquals(null, filesIn(Intent()))
        // Android sends the old intent when the app is opened from the recent ones.
        val again = Intent(Intent.ACTION_VIEW, one).addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        assertEquals(null, filesIn(again))
    }

    @Test
    fun onlyFilesThatTheOtherAppGivesAreRead() {
        // This could be one of noido's own.
        val own = Uri.parse("file:///data/data/io.github.rikardg.noido/files/secret")
        assertEquals(emptyList<Uri>(), filesIn(Intent(Intent.ACTION_VIEW, own)))
        assertEquals(emptyList<Uri>(), filesIn(Intent(Intent.ACTION_VIEW, Uri.parse("https://example.org/a.pdf"))))
        assertEquals(emptyList<Uri>(), filesIn(Intent(Intent.ACTION_VIEW)))
    }

    @Test
    fun whatIsNoFileIsPassedOver() {
        assertEquals(emptyList<Uri>(), filesIn(Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_TEXT, "words")))
        assertEquals(emptyList<Uri>(), filesIn(Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, "content://a")))
        assertEquals(emptyList<Uri>(), filesIn(Intent(Intent.ACTION_SEND_MULTIPLE).putExtra(Intent.EXTRA_STREAM, one)))
    }

    private fun isOffered(action: String, type: String): Boolean {
        val intent = Intent(action).addCategory(Intent.CATEGORY_DEFAULT)
        if (action == Intent.ACTION_VIEW) intent.setDataAndType(one, type) else intent.type = type
        return RuntimeEnvironment.getApplication().packageManager.queryIntentActivities(intent, 0).isNotEmpty()
    }

    @Test
    fun noidoIsOfferedForWhatItOpens() {
        val types = listOf(
            "application/pdf", "application/epub+zip", "text/markdown", "text/x-markdown",
            "application/vnd.comicbook+zip", "application/x-cbz",
        )
        val actions = listOf(Intent.ACTION_VIEW, Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE)
        for (action in actions) for (type in types) assertTrue("$action $type", isOffered(action, type))
        assertTrue(isOffered(Intent.ACTION_VIEW, "text/plain"))
        // Mostly a piece of text that is shared, and no file.
        assertFalse(isOffered(Intent.ACTION_SEND, "text/plain"))
        assertFalse(isOffered(Intent.ACTION_VIEW, "image/png"))
    }
}
