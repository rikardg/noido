package io.github.rikardg.noido

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** The outline over the whole screen, opened at the heading that is current. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun OutlineScreen(headings: List<Heading>, at: Place, reach: Float, onGo: (Goes) -> Unit, onClose: () -> Unit) {
    val outline = remember(headings) { Outline(headings) }
    val current = remember(outline) { outline.current(at, reach) }
    var open by rememberSaveable(outline, stateSaver = openSaver) { mutableStateOf(outline.unfolded(current)) }
    val rows = remember(outline, open) { outline.rows(open) }
    val list = rememberLazyListState(maxOf(0, rows.indexOfFirst { it.index == current } - ROWS_ABOVE))
    Surface(Modifier.fillMaxSize()) {
        Column {
            TopAppBar(
                title = { Text(stringResource(R.string.outline)) },
                navigationIcon = {
                    IconButton(onClose) { Icon(painterResource(R.drawable.ic_close), stringResource(R.string.close)) }
                },
                windowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top),
                colors = TopAppBarDefaults.topAppBarColors(MaterialTheme.colorScheme.surfaceContainer),
            )
            val beside = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom)
            LazyColumn(Modifier.fillMaxSize(), list, beside.asPaddingValues()) {
                items(rows, { it.index }) { row ->
                    HeadingRow(row, row.index == current, onGo) {
                        open = if (row.open) open - row.index else open + row.index
                    }
                }
            }
        }
    }
}

@Composable
private fun HeadingRow(row: Row, current: Boolean, onGo: (Goes) -> Unit, onFold: () -> Unit) {
    val (_, heading, folds, open) = row
    val goes = heading.goes
    val colors = MaterialTheme.colorScheme
    val color = when {
        current -> colors.onSecondaryContainer
        goes == null -> colors.onSurfaceVariant
        else -> colors.onSurface
    }
    val title = heading.title.ifEmpty { stringResource(R.string.untitled) }
    Row(
        Modifier
            .fillMaxWidth()
            .background(if (current) colors.secondaryContainer else Color.Transparent)
            // TalkBack would also say it of those that aren't.
            .then(if (current) Modifier.semantics { selected = true } else Modifier)
            .clickable(goes != null || folds) { if (goes == null) onFold() else onGo(goes) }
            .heightIn(min = 48.dp)
            // The deepest ones still need room for their titles.
            .padding(start = 16.dp + 16.dp * minOf(heading.depth, MOST_INDENTS)),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            title,
            Modifier.weight(1f).padding(vertical = 8.dp),
            color,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
            style = MaterialTheme.typography.bodyLarge,
        )
        if (goes is Goes.To) {
            Text(
                "${goes.place.page + 1}",
                Modifier.padding(start = 16.dp),
                color,
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        // The page numbers are below each other, with a button or without.
        if (!folds) return@Row Spacer(Modifier.width(48.dp))
        IconButton(onFold) {
            val does = stringResource(if (open) R.string.fold else R.string.unfold, title)
            Icon(painterResource(R.drawable.ic_unfold), does, Modifier.rotate(if (open) 180f else 0f), color)
        }
    }
}

private val openSaver = Saver<Set<Int>, IntArray>({ it.toIntArray() }, { it.toSet() })

/** How much of what comes before the reader's place is shown. */
private const val ROWS_ABOVE = 3
private const val MOST_INDENTS = 6
