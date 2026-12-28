package io.github.rikardg.noido

import android.content.ActivityNotFoundException
import android.os.Build
import android.os.Bundle
import android.util.DisplayMetrics
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels

class MainActivity : ComponentActivity() {
    private val opened: Opened by viewModels()
    private val library: Library by viewModels()

    private val picker = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        library.add(uris, screen(), opened::show)
    }

    private val actions = object : ListActions {
        override fun add() = pick()

        override fun stop(file: Adding) = library.stop(file)

        override fun open(entry: Entry) {
            opened.open(entry, screen())
            library.read(entry.id)
        }

        override fun remove(entries: List<Entry>) {
            for (entry in entries) opened.forget(entry.id)
            library.remove(entries)
        }

        override fun keep(entry: Entry) = library.keep(entry.id)

        override fun forgetFailures() {
            library.forgetFailures()
            opened.forgetFailure()
        }

        override fun cover(id: String) = library.cover(id)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        opened.onLeft = library::update
        // The window doesn't know the camera cutout yet before Android 11.
        opened.restore(opened.screen ?: screen())
        setContent {
            App(
                showing = opened.showing,
                listed = Listed(library.entries, library.adding, library.failures + listOfNotNull(opened.failure)),
                actions = actions,
                reader = opened,
            )
        }
    }

    /** Android may close the app from here on, without a word. */
    override fun onStop() {
        super.onStop()
        opened.screen = screen()
        opened.save()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        // Lower levels only say that the app isn't in view.
        if (level >= TRIM_MEMORY_BACKGROUND) opened.release()
    }

    private fun pick() = try {
        // Many apps don't know the type of markdown or comics.
        picker.launch(arrayOf("*/*"))
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(this, R.string.no_picker, Toast.LENGTH_LONG).show()
    }

    /** All of the screen, also when the app has a part of it. */
    private fun screen(): ScreenSize {
        val manager = getSystemService(WindowManager::class.java)
        val (width, height) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            manager.maximumWindowMetrics.bounds.let { it.width() to it.height() }
        } else {
            val metrics = DisplayMetrics()
            @Suppress("DEPRECATION")
            manager.defaultDisplay.getRealMetrics(metrics)
            metrics.widthPixels to metrics.heightPixels
        }
        // The window has none yet if Android made it anew behind the picker.
        val cutout = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            manager.maximumWindowMetrics.windowInsets.displayCutout
        } else {
            window.decorView.rootWindowInsets?.displayCutout
        }
        val metrics = resources.displayMetrics
        return screenSize(
            width,
            height,
            metrics.xdpi,
            metrics.densityDpi,
            cutout?.run { Cutout(safeInsetLeft, safeInsetTop, safeInsetRight, safeInsetBottom) } ?: Cutout(),
        )
    }
}
