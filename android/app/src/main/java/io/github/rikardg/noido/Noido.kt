package io.github.rikardg.noido

import android.app.Application
import java.io.File

class Noido : Application() {
    /** Not for the main thread: the first call may have to tidy up. */
    val shelf by lazy { Shelf(File(filesDir, "documents")) }
}
