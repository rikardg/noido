package io.github.rikardg.noido

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.text.format.Formatter
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.plus
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What the list shows. [entries] is null until they were read. */
data class Listed(
    val entries: List<Entry>?,
    val adding: List<Adding> = emptyList(),
    val failures: List<Failure> = emptyList(),
)

/** What the reader can do in the list. */
interface ListActions {
    fun add()

    fun stop(file: Adding)

    fun open(entry: Entry)

    fun remove(entries: List<Entry>)

    /** Moves one from another app to the others. */
    fun keep(entry: Entry)

    fun forgetFailures()

    /** Slow, for a thread in the background. */
    fun cover(id: String): Bitmap?
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ListScreen(listed: Listed, actions: ListActions) {
    // The id, so that the question survives a turned device.
    var asked by rememberSaveable { mutableStateOf<String?>(null) }
    var allAsked by rememberSaveable { mutableStateOf(false) }
    val entries = listed.entries
    val (sent, own) = entries.orEmpty().partition { it.fromOtherApp }
    val list = rememberLazyListState()
    KeepTopInView(list, listed.adding.size, (own + sent).firstOrNull()?.id)
    val safe = WindowInsets.safeDrawing
    Scaffold(
        contentWindowInsets = safe,
        topBar = {
            TopAppBar(
                { Text(stringResource(R.string.app_name)) },
                windowInsets = safe.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top),
            )
        },
        floatingActionButton = {
            ExtendedFloatingActionButton(
                { Text(stringResource(R.string.add)) },
                // The button hides its text from TalkBack, so the icon has the name.
                { Icon(painterResource(R.drawable.ic_add), stringResource(R.string.add)) },
                actions::add,
            )
        },
    ) { bars ->
        if (entries != null && entries.isEmpty() && listed.adding.isEmpty()) {
            Box(Modifier.fillMaxSize().padding(bars).padding(32.dp), Alignment.Center) {
                Text(stringResource(R.string.empty), textAlign = TextAlign.Center)
            }
        }
        LazyColumn(
            Modifier.fillMaxSize(),
            list,
            // The last row can be scrolled clear of the button.
            contentPadding = bars + PaddingValues(bottom = 88.dp),
        ) {
            items(listed.adding) { AddingRow(it) { actions.stop(it) } }
            items(own, key = { it.id }) { entry ->
                EntryRow(entry, actions, onRemove = { asked = entry.id })
            }
            if (sent.isNotEmpty()) item("sent") { SentHeading { allAsked = true } }
            items(sent, key = { it.id }) { entry ->
                EntryRow(entry, actions, onRemove = { asked = entry.id })
            }
        }
    }
    entries?.find { it.id == asked }?.let { entry ->
        val title = stringResource(R.string.remove_title, titleOf(entry))
        RemoveQuestion(title, stringResource(R.string.remove_text), { asked = null }) {
            actions.remove(listOf(entry))
        }
    }
    if (allAsked && sent.isNotEmpty()) {
        val title = pluralStringResource(R.plurals.remove_all_title, sent.size, sent.size)
        RemoveQuestion(title, stringResource(R.string.remove_all_text), { allAsked = false }) {
            actions.remove(sent)
        }
    }
    if (listed.failures.isNotEmpty()) Failures(listed.failures, actions::forgetFailures)
}

@Composable
private fun RemoveQuestion(title: String, text: String, onDone: () -> Unit, onRemove: () -> Unit) = AlertDialog(
    onDismissRequest = onDone,
    title = { Text(title) },
    text = { Text(text) },
    confirmButton = {
        TextButton({
            onDone()
            onRemove()
        }) { Text(stringResource(R.string.remove)) }
    },
    dismissButton = { TextButton(onDone) { Text(stringResource(R.string.cancel)) } },
)

/** Over the documents that other apps sent. */
@Composable
private fun SentHeading(onRemove: () -> Unit) = Row(
    Modifier.fillMaxWidth().padding(16.dp, 16.dp, 4.dp, 0.dp),
    Arrangement.spacedBy(16.dp),
    Alignment.CenterVertically,
) {
    Text(
        stringResource(R.string.from_other_apps),
        Modifier.weight(1f).semantics { heading() },
        MaterialTheme.colorScheme.primary,
        style = MaterialTheme.typography.titleSmall,
    )
    TextButton(onRemove) { Text(stringResource(R.string.remove_all)) }
}

/**
 * A list stays at the row it shows, also when others come above it. At the
 * top, and when files are added, the reader wants to see the new ones.
 */
@SuppressLint("FrequentlyChangingValue") // Nothing follows it: see below.
@Composable
private fun KeepTopInView(list: LazyListState, files: Int, first: String?) {
    val adding = remember { mutableIntStateOf(files) }
    val before = remember { mutableStateOf(first) }
    // Before the list is laid out with them, so it still says where it was.
    Snapshot.withoutReadObservation {
        val more = files > adding.intValue
        val atTop = list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset == 0
        if (more || (atTop && first != before.value)) list.requestScrollToItem(0)
        adding.intValue = files
        before.value = first
    }
}

@Composable
private fun titleOf(entry: Entry) = entry.title.ifEmpty { stringResource(R.string.untitled) }

@Composable
private fun Failures(failures: List<Failure>, onSeen: () -> Unit) = AlertDialog(
    onDismissRequest = onSeen,
    text = {
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(12.dp)) {
            for (failure in failures) {
                val name = failure.name ?: stringResource(R.string.nameless)
                val what = if (failure.removing) R.string.cannot_remove else R.string.cannot_open
                Text(stringResource(what, name, failure.why))
            }
        }
    },
    confirmButton = { TextButton(onSeen) { Text(stringResource(R.string.ok)) } },
)

@Composable
private fun AddingRow(file: Adding, onStop: () -> Unit) = Row(
    Modifier.fillMaxWidth().padding(16.dp, 8.dp, 4.dp, 8.dp),
    Arrangement.spacedBy(16.dp),
    Alignment.CenterVertically,
) {
    Box(Modifier.size(48.dp), Alignment.Center) { CircularProgressIndicator(Modifier.size(28.dp)) }
    Column(Modifier.weight(1f)) {
        file.name?.let { Text(it, maxLines = 2, overflow = TextOverflow.Ellipsis) }
        Text(stringResource(R.string.adding), style = MaterialTheme.typography.bodyMedium)
    }
    val stop = stringResource(R.string.stop_file, file.name ?: stringResource(R.string.nameless))
    TextButton(onStop, Modifier.semantics { contentDescription = stop }) { Text(stringResource(R.string.stop)) }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun EntryRow(entry: Entry, actions: ListActions, onRemove: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    val more = stringResource(R.string.more, titleOf(entry))
    Row(
        Modifier
            .fillMaxWidth()
            .combinedClickable(onLongClickLabel = more, onLongClick = { menu = true }) { actions.open(entry) }
            .padding(16.dp, 8.dp, 4.dp, 8.dp),
        Arrangement.spacedBy(16.dp),
        Alignment.CenterVertically,
    ) {
        Cover(entry.id, actions)
        Column(Modifier.weight(1f)) {
            Text(titleOf(entry), maxLines = 2, overflow = TextOverflow.Ellipsis)
            val size = Formatter.formatShortFileSize(LocalContext.current, entry.bytes)
            Text(
                entry.progress?.let { stringResource(R.string.size_and_progress, size, percent(it)) } ?: size,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        Box {
            IconButton({ menu = true }) { Icon(painterResource(R.drawable.ic_more), more) }
            DropdownMenu(menu, { menu = false }) {
                if (entry.fromOtherApp) {
                    DropdownMenuItem({ Text(stringResource(R.string.keep)) }, {
                        menu = false
                        actions.keep(entry)
                    })
                }
                DropdownMenuItem({ Text(stringResource(R.string.remove)) }, {
                    menu = false
                    onRemove()
                })
            }
        }
    }
}

/** The start alone is 0, and the end alone 100. */
private fun percent(progress: Float) = when (progress) {
    0f -> 0
    1f -> 100
    else -> (progress * 100).toInt().coerceIn(1, 99)
}

/** The first page. TalkBack passes it by, as the title says more. */
@Composable
private fun Cover(id: String, actions: ListActions) {
    val image by produceState<Bitmap?>(null, id) {
        value = withContext(Dispatchers.IO) { actions.cover(id) }
    }
    val place = Modifier.size(48.dp, 72.dp).background(MaterialTheme.colorScheme.surfaceVariant)
    when (val cover = image) {
        null -> Box(place)
        else -> Image(cover.asImageBitmap(), null, place, Alignment.TopCenter, ContentScale.Fit)
    }
}
