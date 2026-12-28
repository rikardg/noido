package io.github.rikardg.noido

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.os.Build
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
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
import androidx.core.net.toUri
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat.Type
import androidx.core.view.WindowInsetsControllerCompat
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** All of the app, for what it is [showing]. */
@Composable
fun App(
    showing: Showing,
    listed: Listed,
    actions: ListActions,
    reader: Reader,
    news: NewVersion? = null,
) {
    // Outlives the document that is shown, so the list is where it was.
    val screens = rememberSaveableStateHolder()
    MaterialTheme(colors()) {
        Surface(Modifier.fillMaxSize()) {
            when (showing) {
                Showing.List -> screens.SaveableStateProvider("list") { ListScreen(listed, actions) }
                is Showing.Opening -> Opening(reader::leave)
                is Showing.Pages -> key(showing.id) {
                    val title = listed.entries?.find { it.id == showing.id }?.title.orEmpty()
                    // A new version starts afresh. The first one has no key of its
                    // own, to be known again after Android closed the app.
                    val first = remember { showing.document }
                    key(showing.document.takeIf { it !== first }) {
                        Pages(showing.document, title, reader, news)
                    }
                }
            }
            if (listed.failures.isNotEmpty()) Failures(listed.failures, actions::forgetFailures)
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
private fun Pages(document: Document, title: String, reader: Reader, news: NewVersion?) {
    var menu by rememberSaveable { mutableStateOf(false) }
    var page by remember { mutableIntStateOf(reader.place.page) }
    // Where the button goes that is shown after a jump.
    var from by rememberSaveable(stateSaver = placeSaver) { mutableStateOf<Place?>(null) }
    var jumps by remember { mutableIntStateOf(0) }
    // The last one is last.
    var links by rememberSaveable(stateSaver = followedSaver) { mutableStateOf(emptyList<Followed>()) }
    var pages by remember { mutableStateOf<PagesView?>(null) }
    // How far the page was moved sideways when the reader took the slider,
    // and null when they let it go. Their place stays the same until then.
    var looking by remember { mutableStateOf<Float?>(null) }
    val context = LocalContext.current
    var outlineShown by rememberSaveable { mutableStateOf(false) }
    // Null until it is there, which takes a moment for a long document.
    var headings by remember { mutableStateOf<List<Heading>?>(null) }
    LaunchedEffect(menu) {
        if (menu && headings == null) headings = withContext(Dispatchers.IO) { document.headings() }
    }

    /** Offers the way back to [place], if the reader isn't on that page. */
    fun offer(place: Place) {
        from = place.takeIf { it.page != reader.place.page }
        jumps++
    }

    /** Goes to a place the reader chose in the menu. */
    fun jump(place: Place, room: Boolean = false) {
        looking = null
        // The first place counts while the reader looks around.
        val first = from ?: reader.place
        pages?.goTo(place, room, across = if (room) 0f else null)
        offer(first)
    }

    fun follow(goes: Goes) {
        if (goes is Goes.Web) context.openAddress(goes.address)
        val place = (goes as? Goes.To ?: return).place
        val here = reader.place
        val across = pages?.across ?: 0f
        if (pages?.goTo(place, room = true, across = 0f) != true) return
        links = (links + Followed(here, across, reader.place.page)).takeLast(MOST_LINKS)
        offer(here)
    }

    /** Goes to where the last link was followed from. Gives whether there was one. */
    fun returnFromLink(): Boolean {
        while (links.isNotEmpty()) {
            val link = links.last()
            links = links.dropLast(1)
            val here = reader.place
            // The reader may have gone back there in another way.
            if (pages?.goTo(link.from, across = link.across) != true) continue
            // Back is also what somebody does to leave, after reading on.
            if (here.page != link.to) offer(here) else from = null
            return true
        }
        return false
    }
    LaunchedEffect(jumps) {
        delay(WAY_BACK_MS)
        from = null
    }
    BackHandler {
        when {
            outlineShown -> outlineShown = false
            menu -> reader.leave()
            !returnFromLink() -> menu = true
        }
    }
    SystemBars(menu)
    val behind = MaterialTheme.colorScheme.surfaceDim.toArgb()
    AndroidView(
        factory = { context ->
            PagesView(context).also {
                it.onMoved = { place, progress ->
                    if (looking == null) {
                        reader.moved(place, progress)
                        page = place.page
                    }
                }
                it.onMenu = { menu = !menu }
                it.onFollow = ::follow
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

        override fun showOutline() {
            outlineShown = true
        }

        override fun look(page: Int) {
            if (page == pages?.place?.page) return
            val start = reader.place
            val across = looking ?: pages?.across.also { looking = it }
            if (page == start.page) pages?.goTo(start, across = across) else pages?.goTo(Place(page, 0f))
        }

        override fun goTo(page: Int) {
            val across = looking
            looking = null
            if (page != reader.place.page) {
                jump(Place(page, 0f))
            } else if (across != null) {
                // Another finger may have moved the pages.
                pages?.goTo(reader.place, across = across)
            }
        }

        override fun turnPages(turning: Boolean) = reader.turnPages(turning)

        override fun goBack() {
            looking = null
            val link = links.lastOrNull()?.takeIf { it.from == from }
            from?.let { pages?.goTo(it, across = link?.across) }
            if (link != null) links = links.dropLast(1)
            from = null
        }
    }
    if (reader.hint && !menu) TapAreas(reader::hintSeen)
    val state = MenuState(title, page, document.pages.size, reader.turning, !headings.isNullOrEmpty())
    Menu(menu, state, from?.page, actions, news)
    // What was unfolded before the device was turned belongs to the headings.
    AnimatedVisibility(
        outlineShown && headings != null,
        enter = slideInVertically { it } + fadeIn(),
        exit = slideOutVertically { it } + fadeOut(),
    ) {
        val at = reader.place
        val reach = document.pages[at.page].height / 3
        OutlineScreen(headings.orEmpty(), at, reach, onClose = { outlineShown = false }, onGo = { goes ->
            when {
                // It is on its way out, and moves under the finger.
                !outlineShown -> {}
                goes is Goes.Web -> context.openAddress(goes.address)
                goes is Goes.To -> {
                    outlineShown = false
                    menu = false
                    jump(goes.place, room = true)
                }
            }
        })
    }
}

private fun Document.headings() = try {
    outline()
} catch (_: IOException) {
    // The document has other pages to show.
    emptyList()
}

private val placeSaver = listSaver<Place?, Any>(
    save = { place -> place?.run { listOf(page, y) }.orEmpty() },
    restore = { saved -> if (saved.isEmpty()) null else Place(saved[0] as Int, saved[1] as Float) },
)

/** A link that was followed [from] a place, to the page [to]. */
private data class Followed(val from: Place, val across: Float, val to: Int)

private val followedSaver = listSaver<List<Followed>, Any>(
    save = { links -> links.flatMap { listOf(it.from.page, it.from.y, it.across, it.to) } },
    restore = { saved ->
        saved.chunked(4) { (page, y, across, to) ->
            Followed(Place(page as Int, y as Float), across as Float, to as Int)
        }
    },
)

/** Android keeps little for an app that it closes. */
private const val MOST_LINKS = 100

private fun Context.openAddress(address: String) {
    // Android takes a scheme in capitals for another one.
    val uri = address.toUri().normalizeScheme()
    val action = if (uri.scheme == "mailto") Intent.ACTION_SENDTO else Intent.ACTION_VIEW
    try {
        startActivity(Intent(action, uri))
    } catch (_: ActivityNotFoundException) {
        val shortened = if (address.length > 80) address.take(80) + "…" else address
        Toast.makeText(this, getString(R.string.no_app, shortened), Toast.LENGTH_LONG).show()
    }
}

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
