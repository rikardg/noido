package io.github.rikardg.noido

import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/** All of the app, for what it is [showing]. */
@Composable
fun App(showing: Showing, place: Place, onMoved: (Place) -> Unit, onOpen: () -> Unit, onLeave: () -> Unit) {
    MaterialTheme(colors()) {
        Surface(Modifier.fillMaxSize()) {
            when (showing) {
                Showing.Nothing -> Start(null, onOpen)
                is Showing.Failed -> Start(showing, onOpen)
                Showing.Opening -> Opening(onLeave)
                is Showing.Pages -> key(showing.document) { Pages(showing.document, place, onMoved, onLeave) }
            }
        }
    }
}

/** The colours the reader has chosen for the device, where Android has them. */
@Composable
private fun colors() = when {
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> {
        val context = LocalContext.current
        if (isSystemInDarkTheme()) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
    }
    isSystemInDarkTheme() -> darkColorScheme()
    else -> lightColorScheme()
}

@Composable
private fun Middle(content: @Composable () -> Unit) = Column(
    Modifier.fillMaxSize().safeDrawingPadding().padding(24.dp),
    Arrangement.spacedBy(24.dp, Alignment.CenterVertically),
    Alignment.CenterHorizontally,
) { content() }

@Composable
private fun Start(failed: Showing.Failed?, onOpen: () -> Unit) = Middle {
    if (failed != null) {
        val name = failed.name ?: stringResource(R.string.nameless)
        Text(stringResource(R.string.cannot_open, name, failed.why), textAlign = TextAlign.Center)
    }
    Button(onOpen) { Text(stringResource(R.string.open)) }
}

@Composable
private fun Opening(onLeave: () -> Unit) {
    BackHandler(onBack = onLeave)
    Middle {
        CircularProgressIndicator()
        Text(stringResource(R.string.opening))
    }
}

@Composable
private fun Pages(document: Document, place: Place, onMoved: (Place) -> Unit, onLeave: () -> Unit) {
    BackHandler(onBack = onLeave)
    WithoutSystemBars()
    val behind = MaterialTheme.colorScheme.surfaceDim.toArgb()
    AndroidView(
        factory = { context ->
            PagesView(context).also {
                it.onMoved = onMoved
                it.show(document, place)
            }
        },
        modifier = Modifier.fillMaxSize(),
        update = { it.setBackgroundColor(behind) },
    )
}

@Composable
private fun WithoutSystemBars() {
    val window = LocalActivity.current?.window ?: return
    DisposableEffect(window) {
        val bars = WindowCompat.getInsetsController(window, window.decorView)
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { bars.show(WindowInsetsCompat.Type.systemBars()) }
    }
}
