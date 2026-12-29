package io.github.rikardg.noido

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** What the menu shows. Pages count from 0. */
data class MenuState(
    val title: String,
    val page: Int,
    val pages: Int,
    /** Whether the document has an outline. */
    val outline: Boolean,
    val way: Way,
    /** What the reader can choose instead. */
    val choices: List<Way>,
    /** Whether the first page has no other beside it, if there are pairs. */
    val firstAlone: Boolean,
    /** The pages that are on the screen together with one. */
    val with: (Int) -> IntRange,
)

/** What the reader can do in the menu. */
interface MenuActions {
    fun leave()

    fun showOutline()

    /** Shows a page while the reader is choosing one. [goTo] follows. */
    fun look(page: Int)

    fun goTo(page: Int)

    fun read(way: Way)

    fun leaveFirstAlone(alone: Boolean)

    fun goBack()
}

/** A new version of the file that is read, and what the reader can do with it. */
interface NewVersion {
    fun open()

    fun passOver()
}

/**
 * The menu over the pages. The button that goes back to the page [from] and
 * the [news] are there also without it.
 */
@Composable
fun Menu(
    shown: Boolean,
    state: MenuState,
    from: Int?,
    actions: MenuActions,
    news: NewVersion? = null,
) = Column(Modifier.fillMaxSize()) {
    AnimatedVisibility(shown, enter = slideInVertically { -it } + fadeIn(), exit = slideOutVertically { -it } + fadeOut()) {
        TitleBar(state, actions)
    }
    // Taps go through to the pages here.
    Box(Modifier.weight(1f).fillMaxWidth(), Alignment.BottomCenter) {
        val clear = if (shown) Modifier else Modifier.windowInsetsPadding(WindowInsets.safeDrawing)
        Column(clear.padding(16.dp), Arrangement.spacedBy(16.dp), Alignment.CenterHorizontally) {
            if (from != null) {
                FilledTonalButton(actions::goBack) { Text(stringResource(R.string.back_to_page, from + 1)) }
            }
            if (news != null) NewsCard(news)
        }
    }
    AnimatedVisibility(shown, enter = slideInVertically { it } + fadeIn(), exit = slideOutVertically { it } + fadeOut()) {
        ReadingBar(shown, state, actions)
    }
}

@Composable
private fun NewsCard(news: NewVersion) = Surface(
    Modifier.widthIn(max = 480.dp).semantics { liveRegion = LiveRegionMode.Polite },
    MaterialTheme.shapes.medium,
    MaterialTheme.colorScheme.surfaceContainerHigh,
    shadowElevation = 3.dp,
) {
    Column(Modifier.padding(16.dp, 16.dp, 8.dp, 4.dp)) {
        Text(stringResource(R.string.new_version), Modifier.padding(end = 8.dp))
        // Below each other if the letters are large.
        FlowRow(Modifier.align(Alignment.End)) {
            TextButton(news::passOver) { Text(stringResource(R.string.keep_version)) }
            TextButton(news::open) { Text(stringResource(R.string.open_new_version)) }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TitleBar(state: MenuState, actions: MenuActions) = TopAppBar(
    title = {
        Text(state.title.ifEmpty { stringResource(R.string.untitled) }, maxLines = 1, overflow = TextOverflow.Ellipsis)
    },
    navigationIcon = {
        IconButton(actions::leave) { Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back_to_list)) }
    },
    actions = {
        if (state.outline) {
            IconButton(actions::showOutline) {
                Icon(painterResource(R.drawable.ic_outline), stringResource(R.string.outline))
            }
        }
    },
    windowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top),
    colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
)

@Composable
private fun ReadingBar(shown: Boolean, state: MenuState, actions: MenuActions) = Surface(
    Modifier.fillMaxWidth(),
    color = MaterialTheme.colorScheme.surfaceContainer,
) {
    Column(
        Modifier
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom))
            .padding(24.dp, 12.dp),
        Arrangement.spacedBy(4.dp),
        Alignment.CenterHorizontally,
    ) {
        PageSlider(shown, state, actions::look, actions::goTo)
        // The switch is below the choices if there is no room beside them.
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterHorizontally),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            SingleChoiceSegmentedButtonRow(Modifier.widthIn(max = if (state.choices.size > 2) 480.dp else 400.dp).fillMaxWidth()) {
                for ((index, way) in state.choices.withIndex()) {
                    SegmentedButton(
                        state.way == way,
                        { actions.read(way) },
                        SegmentedButtonDefaults.itemShape(index, state.choices.size),
                    ) { Text(stringResource(nameOf(way))) }
                }
            }
            if (state.way == Way.TwoPages) FirstAlone(state.firstAlone, actions::leaveFirstAlone)
        }
    }
}

private fun nameOf(way: Way) = when (way) {
    Way.Turn -> R.string.turn_pages
    Way.TwoPages -> R.string.two_pages
    Way.Scroll -> R.string.scroll
}

@Composable
private fun FirstAlone(alone: Boolean, onChange: (Boolean) -> Unit) = Row(
    Modifier.toggleable(alone, role = Role.Switch, onValueChange = onChange).heightIn(min = 48.dp),
    Arrangement.spacedBy(12.dp),
    Alignment.CenterVertically,
) {
    Text(stringResource(R.string.first_page_alone))
    Switch(alone, onCheckedChange = null)
}

/** Shows the pages it passes, and goes to the one where it is let go. */
@Composable
private fun PageSlider(shown: Boolean, state: MenuState, onLook: (Int) -> Unit, onGo: (Int) -> Unit) {
    var chosen by remember { mutableStateOf<Float?>(null) }
    val page = chosen?.roundToInt() ?: state.page
    val together = state.with(page)
    val where = when (together.first) {
        together.last -> stringResource(R.string.page_of, page + 1, state.pages)
        else -> stringResource(R.string.pages_of, together.first + 1, together.last + 1, state.pages)
    }
    Text(where, style = MaterialTheme.typography.bodyMedium)
    if (state.pages < 2) return
    val name = stringResource(R.string.page)
    val slider = remember { SliderState(state.page.toFloat(), trackRange = 0f..(state.pages - 1).toFloat()) }
    SideEffect { slider.value = chosen ?: state.page.toFloat() }

    fun letGo() {
        chosen?.let { onGo(it.roundToInt()) }
        chosen = null
    }
    // The menu may go while a finger is on it.
    LaunchedEffect(shown) { if (!shown) letGo() }
    Slider(
        slider,
        onValueChange = {
            if (shown) {
                chosen = it
                onLook(it.roundToInt())
            }
        },
        modifier = Modifier.semantics {
            contentDescription = name
            stateDescription = where
        },
        onValueChangeFinished = ::letGo,
    )
}
