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
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.areNavigationBarsVisible
import androidx.compose.foundation.layout.areStatusBarsVisible
import androidx.compose.foundation.layout.displayCutout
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
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToDown
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.LayoutDirection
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

/** All of the app, for what it is [showing]. Back from a document is [onBack]. */
@Composable
fun App(
    showing: Showing,
    listed: Listed,
    actions: ListActions,
    reader: Reader,
    news: NewVersion? = null,
    onBack: () -> Unit = reader::leave,
) {
    // Outlives the document that is shown, so the list is where it was.
    val screens = rememberSaveableStateHolder()
    MaterialTheme(colors()) {
        Surface(Modifier.fillMaxSize()) {
            when (showing) {
                Showing.List -> screens.SaveableStateProvider("list") { ListScreen(listed, actions) }
                is Showing.Opening -> Opening(onBack)
                is Showing.Pages -> key(showing.id) {
                    val title = listed.entries?.find { it.id == showing.id }?.title.orEmpty()
                    // A new version starts afresh. The first one has no key of its
                    // own, to be known again after Android closed the app.
                    val first = remember { showing.document }
                    key(showing.document.takeIf { it !== first }) {
                        Pages(showing.document, title, reader, news, onBack)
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
private fun Opening(onBack: () -> Unit) {
    BackHandler(onBack = onBack)
    Middle {
        CircularProgressIndicator()
        Text(stringResource(R.string.opening))
    }
}

@Composable
private fun Pages(document: Document, title: String, reader: Reader, news: NewVersion?, onBack: () -> Unit) {
    var menu by rememberSaveable { mutableStateOf(false) }
    var page by remember { mutableIntStateOf(reader.place.page) }
    // Where the button goes that is shown after a jump.
    var from by rememberSaveable(stateSaver = placeSaver) { mutableStateOf<Place?>(null) }
    // How many of the links were followed before that. It undoes the others.
    var linksBefore by rememberSaveable { mutableIntStateOf(0) }
    var jumps by remember { mutableIntStateOf(0) }
    // The links and headings the reader went to, the latest last.
    var links by rememberSaveable(stateSaver = followedSaver) { mutableStateOf(emptyList<Followed>()) }
    var pages by remember { mutableStateOf<PagesView?>(null) }
    // How far the page was moved sideways when the reader took the slider,
    // and null when they let it go. Their place stays the same until then.
    var looking by remember { mutableStateOf<Float?>(null) }
    val context = LocalContext.current
    val itsSide = LocalWindowInfo.current.containerSize.run { width > height }
    val tablet = LocalConfiguration.current.smallestScreenWidthDp >= Ways.TABLET_DP
    val ways = reader.ways
    val way = ways.on(itsSide, tablet)
    // Which pages are side by side. The view has the first functions for good.
    val pairs by rememberUpdatedState(remember(document, way, ways.firstAlone) {
        if (way == Way.TwoPages) Groups.pairs(document.pages, ways.firstAlone) else null
    })

    /** The pages that are on the screen together with [page] when they are turned. */
    fun with(page: Int) = pairs?.run { get(of(page)) } ?: page..page
    var outlineShown by rememberSaveable { mutableStateOf(false) }
    // Null until it is there, which takes a moment for a long document.
    var headings by remember { mutableStateOf<List<Heading>?>(null) }
    LaunchedEffect(menu) {
        if (menu && headings == null) headings = withContext(Dispatchers.IO) { document.headings() }
    }

    /** Offers the way back to [place], if the reader isn't on that page. */
    fun offer(place: Place) {
        from = place.takeIf { reader.place.page !in with(it.page) }
        jumps++
    }

    /** Goes to a place the reader chose in the menu. Gives whether that is another. */
    fun jump(place: Place, room: Boolean = false): Boolean {
        looking = null
        // The first place counts while the reader looks around.
        if (from == null) linksBefore = links.size
        val first = from ?: reader.place
        val another = pages?.goTo(place, room, across = if (room) 0f else null) == true
        offer(first)
        return another
    }

    /** Has Back return to [place] from where the reader is now. */
    fun returnTo(place: Place, across: Float) {
        links = (links + Followed(place, across, reader.place)).takeLast(MOST_LINKS)
    }

    fun goToHeading(place: Place) {
        val here = reader.place
        val across = pages?.across ?: 0f
        if (jump(place, room = true)) returnTo(here, across)
    }

    fun follow(goes: Goes) {
        if (goes is Goes.Web) context.openAddress(goes.address)
        val place = (goes as? Goes.To ?: return).place
        val here = reader.place
        val across = pages?.across ?: 0f
        if (pages?.goTo(place, room = true, across = 0f) != true) return
        linksBefore = links.size
        returnTo(here, across)
        offer(here)
    }

    /**
     * Goes to where the last link or heading was chosen. After reading on,
     * it first goes to where that led. Gives whether there was one.
     */
    fun returnFromLink(): Boolean {
        while (links.isNotEmpty()) {
            val link = links.last()
            val here = reader.place
            val readOn = here.page !in with(link.to.page) && here.page !in with(link.from.page)
            if (readOn && pages?.goTo(link.to, across = 0f) == true) {
                linksBefore = links.size
                offer(here)
                return true
            }
            links = links.dropLast(1)
            linksBefore = minOf(linksBefore, links.size)
            // The reader may have gone back there in another way.
            if (pages?.goTo(link.from, across = link.across) != true) continue
            // The way to where they read on is still offered.
            if (from?.let { reader.place.page in with(it.page) } == true) from = null else jumps++
            return true
        }
        return false
    }
    LaunchedEffect(jumps) {
        delay(WAY_BACK_MS)
        from = null
    }
    // Whether the menu came with the bars of Android, and not for the reader.
    var withBars by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(menu) { if (!menu) withBars = false }
    // From when a finger comes down until it is lifted. Android can take the
    // touch for Back, and then it isn't lifted here.
    var touching by remember { mutableStateOf(false) }
    // Whether the same swipe has brought the menu, and may still be Back.
    var sameSwipe by remember { mutableStateOf(false) }
    BackHandler {
        val first = sameSwipe
        sameSwipe = false
        when {
            outlineShown -> outlineShown = false
            withBars && returnFromLink() -> menu = false
            // The menu is what this Back is for.
            menu && first -> {}
            menu -> {
                // Android may save the state before this is off the screen, and
                // give it back when the document is opened again.
                menu = false
                links = emptyList()
                linksBefore = 0
                from = null
                onBack()
            }
            !returnFromLink() -> menu = true
        }
    }
    SystemBars(menu, onSwipedIn = {
        menu = true
        withBars = true
        sameSwipe = touching
    })
    val behind = MaterialTheme.colorScheme.surfaceDim.toArgb()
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
            if (page !in with(reader.place.page)) {
                jump(Place(page, 0f))
            } else if (across != null) {
                // Another finger may have moved the pages.
                pages?.goTo(reader.place, across = across)
            }
        }

        override fun read(way: Way) = reader.choose(reader.ways.with(way, itsSide))

        override fun leaveFirstAlone(alone: Boolean) = reader.choose(reader.ways.copy(firstAlone = alone))

        override fun goBack() {
            looking = null
            val link = links.getOrNull(linksBefore)?.takeIf { it.from == from }
            from?.let { pages?.goTo(it, across = link?.across) }
            links = links.take(linksBefore)
            from = null
        }
    }
    val side = WindowInsets.displayCutout.run {
        val density = LocalDensity.current
        maxOf(getLeft(density, LayoutDirection.Ltr), getRight(density, LayoutDirection.Ltr))
    }
    Box(Modifier.fillMaxSize().onTouch {
        touching = it
        sameSwipe = false
    }) {
        AndroidView(
            factory = { context ->
                PagesView(context).also {
                    it.side = side
                    it.onMoved = { place, progress ->
                        if (looking == null) {
                            reader.moved(place, progress, it.read)
                            page = place.page
                        }
                    }
                    it.onMenu = { menu = !menu }
                    it.onFollow = ::follow
                    it.onZoomed = reader::zoomed
                    it.show(document, reader.place, reader.ways, reader.zooms, reader.read)
                    pages = it
                }
            },
            modifier = Modifier.fillMaxSize(),
            update = {
                it.setBackgroundColor(behind)
                it.menuShown = menu
                it.side = side
                it.read(reader.ways)
            },
        )
        if (reader.hint && way != Way.Scroll && !menu) TapAreas(reader::hintSeen)
        val state = MenuState(
            title, page, document.pages.size, !headings.isNullOrEmpty(), way,
            choices = if (itsSide) Way.entries else Way.entries - Way.TwoPages,
            firstAlone = ways.firstAlone,
            with = ::with,
        )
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
                        goToHeading(goes.place)
                    }
                }
            })
        }
    }
}

/**
 * Tells when a finger comes down or is lifted, whatever is done with it, but
 * not when Android takes the touch.
 */
private fun Modifier.onTouch(touching: (Boolean) -> Unit) = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) {
            val event = awaitPointerEvent(PointerEventPass.Initial)
            if (event.changes.any { it.changedToDown() }) touching(true)
            if (event.changes.any { it.changedToUp() }) touching(false)
        }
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

/** A link or heading that was followed [from] a place [to] another. */
internal data class Followed(val from: Place, val across: Float, val to: Place)

private val followedSaver = listSaver<List<Followed>, Any>(
    save = { links -> links.flatMap { listOf(it.from.page, it.from.y, it.across, it.to.page, it.to.y) } },
    restore = ::followedOf,
)

/** Passes over what another version of the app has saved in another way. */
internal fun followedOf(saved: List<Any>) = saved.chunked(5).mapNotNull {
    val from = placeOf(it.getOrNull(0), it.getOrNull(1)) ?: return@mapNotNull null
    val across = it.getOrNull(2) as? Float ?: return@mapNotNull null
    val to = placeOf(it.getOrNull(3), it.getOrNull(4)) ?: return@mapNotNull null
    Followed(from, across, to)
}

private fun placeOf(page: Any?, y: Any?) = if (page is Int && y is Float) Place(page, y) else null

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

/**
 * Shows or hides the bars of Android. They are there again in the list.
 * Tells when the reader has brought them back with a swipe.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SystemBars(shown: Boolean, onSwipedIn: () -> Unit) {
    val window = LocalActivity.current?.window ?: return
    val bars = remember(window) { WindowCompat.getInsetsController(window, window.decorView) }
    LaunchedEffect(bars, shown) {
        // With the transient bars, only the second swipe from the edge is Back.
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_DEFAULT
        if (shown) bars.show(Type.systemBars()) else bars.hide(Type.systemBars())
    }
    DisposableEffect(bars) { onDispose { bars.show(Type.systemBars()) } }
    val there = WindowInsets.areStatusBarsVisible || WindowInsets.areNavigationBarsVisible
    // Another window in front, like a dialog, can have bars of its own.
    val inFront = LocalWindowInfo.current.isWindowFocused
    var hidden by remember { mutableStateOf(false) }
    LaunchedEffect(there, inFront) {
        if (there && inFront && hidden && !shown) onSwipedIn()
        hidden = !there && inFront
    }
}
