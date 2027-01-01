package io.github.rikardg.noido

import android.content.ActivityNotFoundException
import android.content.Intent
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
        library.add(uris, screen(), ready = opened::show)
    }

    internal val actions = object : ListActions {
        override fun add() = pick()

        override fun stop(file: Adding) = library.stop(file)

        override fun open(entry: Entry) {
            opened.open(entry, screen())
            library.read(entry.id)
            library.look(entry.id)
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
        // Else the files were opened before the screen was made anew.
        if (savedInstanceState == null || opened.wasExpecting) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                receive(intent)
            } else {
                // Once the window is there, and knows the cutout.
                window.decorView.post { receive(intent) }
            }
        }
        setContent {
            App(
                showing = opened.showing,
                listed = Listed(library.entries, library.adding, library.failures + listOfNotNull(opened.failure)),
                actions = actions,
                reader = opened,
                news = newVersion(),
                onBack = ::back,
            )
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Android gives this one again if it has to close the app.
        setIntent(intent)
        receive(intent)
    }

    /** The new version of the document that is shown, if there is one. */
    internal fun newVersion(): NewVersion? {
        val shown = (opened.showing as? Showing.Pages)?.id ?: return null
        if (library.newer?.id != shown) return null
        return object : NewVersion {
            override fun open() {
                val renewing = opened.renew() ?: return
                library.renew(screen(), renewing::fail) { document, same ->
                    renewing.show(document)
                    if (same) {
                        Toast.makeText(this@MainActivity, R.string.same_version, Toast.LENGTH_LONG).show()
                    }
                }
            }

            override fun passOver() = library.passOver()
        }
    }

    /** Whether the reader is on the way to the app that sent the document. */
    private var returning = false

    /** Leaves the document, for the app that sent it or else for the list. */
    internal fun back() {
        // On a split screen noido would stay, next to the other app.
        if (opened.fromOtherApp && isInMultiWindowMode) return finish()
        // The list would be seen for a moment, so it comes once noido is gone.
        returning = opened.fromOtherApp && moveTaskToBack(true)
        if (!returning) opened.leave()
    }

    /** Opens what another app sent, if it did. */
    private fun receive(intent: Intent) {
        returning = false
        val files = filesIn(intent) ?: return opened.forgetOtherApp()
        if (files.size == 1) {
            val arriving = opened.expect()
            library.add(files, screen(), fromOtherApp = true, arriving::fail, arriving::show)
            return
        }
        opened.leave()
        if (files.isEmpty()) library.addNothing()
        library.add(files, screen(), fromOtherApp = true) { _, _, _ -> }
    }

    override fun onResume() {
        super.onResume()
        // The reader came right back, and reads on.
        returning = false
    }

    /** Android may close the app from here on, without a word. */
    override fun onStop() {
        super.onStop()
        opened.screen = screen()
        if (returning) opened.leave() else opened.save()
        returning = false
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
    internal fun screen(): ScreenSize {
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
