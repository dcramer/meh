package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlin.math.roundToInt
import org.json.JSONObject

@Composable
fun NotificationsScreen(gateway: Gateway, showSidebar: (() -> Unit)?, go: (String) -> Unit) {
    val look = LocalLook.current
    var all by rememberSaveable { mutableStateOf(false) }
    val history = if (all) gateway.state.obj("history") else null
    val days = history?.rows("days").orEmpty()
    val shown = if (all) days.flatMap { it.rows("lines") } else gateway.state.rows("unread")
    val todos = gateway.state.rows("todos")
    val updates = gateway.state.rows("updates")
    val readable = shown.filter { it.bool("can_read") }.map { it.str("id") }
    val news = if (LocalCovered.current) "" else gateway.state.str("news")
    LifecycleResumeEffect(news) {
        if (news.isNotEmpty()) gateway.ask("see_notifications")
        onPauseOrDispose {}
    }
    DisposableEffect(all) {
        if (all) gateway.ask("history", "on" to true)
        onDispose { if (all) gateway.ask("history", "on" to false) }
    }
    BackHandler(all) { all = false }
    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val margin = ReadingColumn.within(maxWidth).margin
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            SettingsBar("Notifications", if (all) ({ all = false }) else null, showSidebar = showSidebar) {
                if (readable.isNotEmpty()) {
                    IconButton("check-check", "Mark all as read") {
                        gateway.ask("read_notifications", "ids" to readable)
                    }
                }
                if (history?.bool("can_clear") == true) {
                    IconButton("brush-cleaning", "Clear all") {
                        gateway.ask("clear_notifications", "ids" to readable)
                    }
                }
            }
            LazyColumn(
                Modifier.widthIn(max = 640.dp).fillMaxWidth(),
                contentPadding = PaddingValues(horizontal = margin)
            ) {
                if (!all) {
                    itemsIndexed(todos, key = { _, row -> row.str("key") }) { at, row ->
                        TodoRow(gateway, row, at == 0, at == todos.lastIndex)
                    }
                    if (todos.isNotEmpty()) item { Spacer(Modifier.height(8.dp)) }
                    items(updates, key = { "update-" + it.str("key") }) { UpdateRow(it) }
                    items(shown, key = { it.str("id") }) { line -> NotificationRow(gateway, line, go) }
                    if (shown.isEmpty() && todos.isEmpty() && updates.isEmpty()) item { EmptyLine(gateway.state.str("nothing_new")) }
                    item {
                        Box(Modifier.fillMaxWidth().height(Size.row).press { all = true }, Alignment.Center) {
                            Text("Show all", style = Type.control, color = look.quiet)
                        }
                    }
                } else if (history != null) {
                    for (day in days) {
                        item {
                            Box(Modifier.heightIn(min = Size.row).padding(top = 14.dp, bottom = 2.dp), Alignment.CenterStart) {
                                Text(day.str("name"), Modifier.semantics { heading() }, style = Type.heading, color = look.text)
                            }
                        }
                        items(day.rows("lines"), key = { it.str("id") }) { line -> NotificationRow(gateway, line, go) }
                    }
                    if (!history.bool("complete")) item {
                        Spacer(Modifier.height(1.dp))
                        LaunchedEffect(shown.size) { gateway.ask("older_history") }
                    }
                    if (!history.isNull("ends_with")) item { EmptyLine(history.str("ends_with")) }
                }
            }
        }
    }
}

@Composable
private fun EmptyLine(words: String) {
    Text(words, Modifier.padding(vertical = 12.dp), style = Type.control, color = LocalLook.current.quiet)
}

@Composable
private fun NotificationRow(gateway: Gateway, line: JSONObject, go: (String) -> Unit) {
    val look = LocalLook.current
    val id = line.str("id")
    val thread = line.str("thread")
    val actions = buildList<Pair<String, () -> Unit>> {
        if (line.bool("can_read")) add("Mark as read" to { gateway.ask("read_notifications", "ids" to listOf(id)) })
        if (line.bool("can_put_back")) add("Mark as unread" to { gateway.act(thread, "unread") })
        if (line.bool("can_restore")) add("Restore" to {
            gateway.ask("read_notifications", "ids" to listOf(id))
            gateway.act(thread, "restore")
        })
    }
    SwipeRow(
        actions, if (!line.isNull("within") || !line.isNull("words")) 56.dp else Size.row,
        Modifier.semantics { contentDescription = line.str("aloud") }, if (thread.isEmpty()) null else ({ go(thread) })
    ) {
        val unread = line.bool("is_unread")
        val tint = if (!line.isNull("tone")) look.colour(line.str("tone")) else if (unread) look.text else look.faint
        Icon(line.str("icon"), color = tint)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                line.str("title"), style = if (unread) Type.sans(Size.control, FontWeight.SemiBold) else Type.control,
                color = if (unread) look.text else look.thread, maxLines = 1, overflow = TextOverflow.Ellipsis
            )
            if (!line.isNull("within") || !line.isNull("words")) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (!line.isNull("within")) Within(line.str("within"))
                    if (!line.isNull("words")) {
                        Text(line.str("words"), style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (line.str("detail").isNotEmpty()) Text(line.str("detail"), style = Type.note, color = look.faint)
            Text(line.str("when"), style = Type.note, color = look.faint)
        }
        StateMark(line.str("state"))
    }
}

@Composable
internal fun SwipeRow(
    actions: List<Pair<String, () -> Unit>>,
    height: Dp,
    modifier: Modifier = Modifier,
    open: (() -> Unit)? = null,
    ground: Color = LocalLook.current.ink,
    shape: Shape = RectangleShape,
    inside: PaddingValues = PaddingValues(),
    content: @Composable RowScope.() -> Unit
) {
    val look = LocalLook.current
    var menu by remember { mutableStateOf(false) }
    var revealed by remember { mutableStateOf(false) }
    var dragged by remember { mutableStateOf<Float?>(null) }
    val width = with(LocalDensity.current) { (116.dp * actions.size).toPx() }
    val offset by animateFloatAsState(
        dragged ?: if (revealed) -width else 0f,
        tween(if (dragged != null || LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
    )
    fun choose(action: () -> Unit) {
        menu = false
        revealed = false
        action()
    }
    Box(Modifier.fillMaxWidth().clip(shape)) {
        if (offset < 0) Row(Modifier.matchParentSize(), horizontalArrangement = Arrangement.End) {
            for ((label, action) in actions) {
                Box(
                    Modifier.width(116.dp).fillMaxHeight().background(look.text).press { choose(action) },
                    contentAlignment = Alignment.Center
                ) { Text(label, style = Type.control, color = look.ink) }
            }
        }
        Row(
            Modifier.fillMaxWidth().offset { IntOffset(offset.roundToInt(), 0) }.background(ground)
                .draggable(
                    rememberDraggableState { dragged = ((dragged ?: offset) + it).coerceIn(-width, 0f) },
                    Orientation.Horizontal, enabled = actions.isNotEmpty(),
                    onDragStopped = { velocity ->
                        revealed = (dragged ?: offset) + velocity * 0.2f < -width * 0.5f
                        dragged = null
                    }
                ).combinedClickable(
                    interactionSource = remember { MutableInteractionSource() }, indication = null,
                    onClick = { if (revealed) revealed = false else open?.invoke() },
                    onLongClick = if (actions.isEmpty()) null else ({ menu = true })
                ).then(modifier).heightIn(min = height).padding(inside),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            content()
        }
        Menu(menu, { menu = false }, 190.dp) {
            for ((label, action) in actions) MenuChoice(label) { choose(action) }
        }
    }
}
