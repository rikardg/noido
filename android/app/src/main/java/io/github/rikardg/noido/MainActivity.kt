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

    private val picker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) opened.open(uri, screen())
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            App(
                showing = opened.showing,
                place = opened.place,
                onMoved = { opened.place = it },
                onOpen = ::pick,
                onLeave = opened::leave,
            )
        }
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
