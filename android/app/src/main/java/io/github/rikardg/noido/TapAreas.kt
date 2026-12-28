package io.github.rikardg.noido

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp

/** Shows over the page what a tap does where, until there is one. */
@Composable
fun TapAreas(onSeen: () -> Unit) = BoxWithConstraints(Modifier.fillMaxSize().clickable(onClick = onSeen)) {
    val density = LocalDensity.current
    val cutout = WindowInsets.displayCutout.getTop(density)
    val strip = with(density) { stripOf(constraints.maxHeight, cutout, this.density).toDp() }
    val colors = MaterialTheme.colorScheme
    val menu = Modifier.background(colors.inverseSurface.copy(alpha = SHADE))
    val turn = Modifier.background(colors.primaryContainer.copy(alpha = SHADE)).fillMaxHeight()
    Column {
        Box(menu.fillMaxWidth().height(strip))
        Row(Modifier.weight(1f)) {
            Area(stringResource(R.string.previous_page), colors.primaryContainer, turn.weight(SIDE))
            Area(stringResource(R.string.menu), colors.inverseSurface, menu.fillMaxHeight().weight(1 - 2 * SIDE))
            Area(stringResource(R.string.next_page), colors.primaryContainer, turn.weight(SIDE))
        }
    }
}

@Composable
private fun Area(what: String, color: Color, modifier: Modifier) = Box(modifier.testTag(what), Alignment.Center) {
    // On a ground of its own, as the text of the page shows through.
    Surface(Modifier.padding(4.dp), MaterialTheme.shapes.medium, color) {
        Text(what, Modifier.padding(4.dp), textAlign = TextAlign.Center, style = MaterialTheme.typography.labelMedium)
    }
}

private const val SHADE = 0.7f
