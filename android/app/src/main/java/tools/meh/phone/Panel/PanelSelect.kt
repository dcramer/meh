package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.json.JSONObject

class PickMenu {
    var pick by mutableStateOf<JSONObject?>(null)
        private set
    var below by mutableStateOf(Rect.Zero)
        private set
    var chooses: (JSONObject) -> Unit = {}
        private set
    var pane: LayoutCoordinates? = null

    fun opens(pick: JSONObject, from: LayoutCoordinates, chooses: (JSONObject) -> Unit) {
        val pane = pane?.takeIf { it.isAttached } ?: return
        below = pane.localBoundingBoxOf(from, clipBounds = false)
        this.chooses = chooses
        this.pick = pick
    }

    fun close() {
        pick = null
    }
}

private fun JSONObject.fitsSegmented(availableWidth: Dp, fontScale: Float): Boolean {
    if (!bool("is_segmented")) return false
    val lines = rows("lines")
    if (lines.isEmpty()) return false
    val charWidth = 9.2f * fontScale.coerceAtLeast(1f)
    val pad = 16f
    val maxSegment = lines.maxOf { it.str("name").length * charWidth + pad }
    val needed = maxSegment * lines.size + (lines.size - 1).coerceAtLeast(0) * 2f + 6f
    return needed <= availableWidth.value
}

@Composable
private fun SegmentedPickControl(on: OnPanel, pick: JSONObject) {
    val look = LocalLook.current
    val lines = remember(pick) { pick.rows("lines") }
    val label = pick.str("label")
    var pending by remember(pick, on.hasFailed) { mutableStateOf<String?>(null) }
    val isBlocked = on.isBusy
    Row(
        Modifier
            .fillMaxWidth()
            .background(look.panel, RoundedCornerShape(Rounded.card))
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp)
    ) {
        for (line in lines) {
            val name = line.str("name")
            val opens = line.str("opens")
            val isChosen = line.bool("is_chosen")
            val active = if (pending != null) pending == opens else isChosen
            val ground = if (!active) Color.Transparent else if (look.isDark) look.raise2 else look.ink
            Box(
                Modifier
                    .weight(1f)
                    .defaultMinSize(minHeight = 48.dp)
                    .press(!isBlocked) {
                        if (pending == null && isChosen && !on.hasFailed) return@press
                        pending = opens
                        on.pick(opens)
                    }
                    .semantics {
                        contentDescription = "$label: $name"
                        selected = active
                    }
                    .background(ground, RoundedCornerShape(Rounded.control))
                    .padding(horizontal = 6.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    name,
                    style = if (active) Type.sans(Size.control, FontWeight.SemiBold) else Type.control,
                    color = if (active) look.text else look.quiet,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}

@Composable
fun PickButton(on: OnPanel, pick: JSONObject, modifier: Modifier = Modifier) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    var its by remember { mutableStateOf<LayoutCoordinates?>(null) }
    val label = pick.str("label")
    val says = pick.str("says")
    val hasAction = remember(pick) { pick.rows("lines").any { !it.isNull("does") } }
    fun opens() {
        focus.clearFocus()
        its?.let { from -> on.menu.opens(pick, from) { line -> on.chooses(line) } }
    }
    LaunchedEffect(its != null) { if (its != null && on.gateway.taps("pick")) opens() }
    Row(
        modifier.height(Size.row).onGloballyPositioned { its = it }.press(!(hasAction && on.waits) && !on.isBusy, ::opens)
            .semantics(mergeDescendants = true) {
                contentDescription = label
                stateDescription = says
            }
            .background(look.raise2, RoundedCornerShape(Rounded.control)).padding(start = 14.dp, end = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Text(
            says, Modifier.weight(1f), style = Type.control, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        Icon("chevron-down", 14.dp)
    }
}

@Composable
fun PickRow(on: OnPanel, picks: List<JSONObject>, modifier: Modifier = Modifier) {
    val fontScale = LocalDensity.current.fontScale
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val segmented = picks.filter { it.fitsSegmented(maxWidth, fontScale) }
        val dropdowns = picks.filter { !it.fitsSegmented(maxWidth, fontScale) }
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (pick in segmented) {
                SegmentedPickControl(on, pick)
            }
            if (dropdowns.isNotEmpty()) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (pick in dropdowns) PickButton(on, pick, Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
fun PanelPick(on: OnPanel, pick: JSONObject) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(pick.str("label"), style = Type.besideTitle, color = look.quiet)
        PickButton(on, pick, Modifier.fillMaxWidth())
        val detail = pick.str("detail")
        if (detail.isNotEmpty()) Text(detail, style = Type.besideTitle, color = look.quiet)
    }
}

@Composable
fun WithPicks(menu: PickMenu, isDialog: Boolean = false, content: @Composable BoxScope.() -> Unit) {
    val whole = if (isDialog) Modifier.fillMaxWidth() else Modifier.fillMaxSize()
    Box(whole.onGloballyPositioned { menu.pane = it }) {
        val pick = menu.pick
        val isBehind = if (pick != null) Modifier.clearAndSetSemantics {} else Modifier
        Box(isBehind.then(whole), content = content)
        if (pick != null) Box(Modifier.matchParentSize()) { OpenPick(menu, pick) }
    }
}

@Composable
private fun OpenPick(menu: PickMenu, pick: JSONObject) {
    val look = LocalLook.current
    val isStill = LocalStill.current
    val shown = remember(pick) { Animatable(if (isStill) 1f else 0f) }
    LaunchedEffect(pick) { shown.animateTo(1f, tween(Motion.quick, easing = Motion.curve)) }
    BackHandler(!LocalUnderThreads.current, menu::close)
    Spacer(
        Modifier.fillMaxSize().graphicsLayer { alpha = shown.value }.background(look.ink.copy(alpha = 0.6f))
            .clickable(null, null, onClick = menu::close).semantics { contentDescription = "Close the menu" }
    )
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val lines = remember(pick) { pick.rows("lines") }
        val width = minOf(270.dp, maxWidth - 24.dp)
        val edge = 12.dp
        val density = LocalDensity.current
        var typed by remember(pick) { mutableStateOf("") }
        val isMany = lines.size > 8
        val found = lines.filter { it.str("name").contains(typed.trim(), ignoreCase = true) }
        val start = with(density) { menu.below.left.toDp() }.coerceAtMost(maxWidth - width - edge).coerceAtLeast(edge)
        val label = pick.str("label")
        Column(
            Modifier.layout { its, space ->
                val margin = edge.roundToPx()
                val most = (space.maxHeight - margin * 2).coerceAtLeast(0)
                val menuItself = its.measure(space.copy(minWidth = 0, minHeight = 0, maxHeight = most))
                val top = (menu.below.bottom + 8.dp.toPx()).toInt()
                val last = (space.maxHeight - margin - menuItself.height).coerceAtLeast(margin)
                layout(space.maxWidth, space.maxHeight) { menuItself.place(start.roundToPx(), minOf(top, last)) }
            }.width(width).heightIn(max = 420.dp).graphicsLayer {
                alpha = shown.value
                scaleX = 0.96f + 0.04f * shown.value
                scaleY = scaleX
                transformOrigin = TransformOrigin(0.5f, 0f)
            }.background(look.pop, RoundedCornerShape(Rounded.popup)).semantics { paneTitle = label }.padding(6.dp)
        ) {
            if (isMany) SearchField(typed, "Search", Modifier.padding(bottom = 6.dp), hasIcon = true) { typed = it }
            if (found.isEmpty()) MenuTitle("No matches")
            LazyColumn(Modifier.weight(1f, fill = false)) {
                items(found) { line ->
                    ChoiceRow(line, look.raise3) {
                        menu.close()
                        menu.chooses(line)
                    }
                }
            }
        }
    }
}
