package io.github.rikardg.noido

import android.content.Intent
import android.net.Uri
import androidx.core.content.IntentCompat

/**
 * The files that another app sent with [intent], which may be none that can
 * be read. Null if it isn't about files.
 */
fun filesIn(intent: Intent): List<Uri>? {
    // The reader comes back to noido: these files were opened before.
    if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return null
    val files = try {
        when (intent.action) {
            Intent.ACTION_VIEW -> listOf(intent.data)
            Intent.ACTION_SEND ->
                listOf(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE ->
                IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            else -> return null
        }
    } catch (_: RuntimeException) {
        // The other app may have put anything in it.
        emptyList()
    }
    // A path could lead to a file of noido itself, which that app can't read.
    return files.filterNotNull().filter { it.scheme == "content" }.distinct()
}
