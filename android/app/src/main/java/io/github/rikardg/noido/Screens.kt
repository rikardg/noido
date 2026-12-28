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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat.Type
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.delay

/** All of the app, for what it is [showing]. */
@Composable
fun App(
    showing: Showing,
    listed: Listed,
    actions: ListActions,
    reader: Reader,
) {
    // Outlives the document that is shown, so the list is where it was.
    val screens = rememberSaveableStateHolder()
    MaterialTheme(colors()) {
        Surface(Modifier.fillMaxSize()) {
            when (showing) {
                Showing.List -> screens.SaveableStateProvider("list") { ListScreen(listed, actions) }
                is Showing.Opening -> Opening(reader::leave)
                is Showing.Pages -> key(showing.document) {
                    val title = listed.entries?.find { it.id == showing.id }?.title.orEmpty()
                    Pages(showing.document, title, reader)
                }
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
private fun Opening(onLeave: () -> Unit) {
    BackHandler(onBack = onLeave)
    Middle {
        CircularProgressIndicator()
        Text(stringResource(R.string.opening))
    }
}

@Composable
private fun Pages(document: Document, title: String, reader: Reader) {
    var menu by rememberSaveable { mutableStateOf(false) }
    var page by remember { mutableIntStateOf(reader.place.page) }
    // Where the reader was before the slider.
    var from by rememberSaveable(stateSaver = placeSaver) { mutableStateOf<Place?>(null) }
    var jumps by remember { mutableIntStateOf(0) }
    var pages by remember { mutableStateOf<PagesView?>(null) }
    LaunchedEffect(jumps) {
        delay(WAY_BACK_MS)
        from = null
    }
    BackHandler { if (menu) reader.leave() else menu = true }
    SystemBars(menu)
    val behind = MaterialTheme.colorScheme.surfaceDim.toArgb()
    AndroidView(
        factory = { context ->
            PagesView(context).also {
                it.onMoved = { place, progress ->
                    reader.moved(place, progress)
                    page = place.page
                }
                it.onMenu = { menu = !menu }
                it.show(document, reader.place, reader.turning)
                pages = it
            }
        },
        modifier = Modifier.fillMaxSize(),
        update = {
            it.setBackgroundColor(behind)
            it.menuShown = menu
            it.turnPages(reader.turning)
        },
    )
    val actions = object : MenuActions {
        override fun leave() = reader.leave()

        override fun goTo(page: Int) {
            if (page == reader.place.page) return
            // The first place counts while the reader looks around.
            if (from == null) from = reader.place
            jumps++
            pages?.goTo(Place(page, 0f))
            if (page == from?.page) from = null
        }

        override fun turnPages(turning: Boolean) = reader.turnPages(turning)

        override fun goBack() {
            from?.let { pages?.goTo(it) }
            from = null
        }
    }
    if (reader.hint && !menu) TapAreas(reader::hintSeen)
    Menu(menu, MenuState(title, page, document.pages.size, reader.turning), from?.page, actions)
}

private val placeSaver = listSaver<Place?, Any>(
    save = { place -> place?.run { listOf(page, y) }.orEmpty() },
    restore = { saved -> if (saved.isEmpty()) null else Place(saved[0] as Int, saved[1] as Float) },
)

/** How long the button that goes back is shown. */
private const val WAY_BACK_MS = 6000L

/** Shows or hides the bars of Android. They are there again in the list. */
@Composable
private fun SystemBars(shown: Boolean) {
    val window = LocalActivity.current?.window ?: return
    val bars = remember(window) { WindowCompat.getInsetsController(window, window.decorView) }
    LaunchedEffect(bars, shown) {
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (shown) bars.show(Type.systemBars()) else bars.hide(Type.systemBars())
    }
    DisposableEffect(bars) { onDispose { bars.show(Type.systemBars()) } }
}
