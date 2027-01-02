package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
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

@Composable
fun NotificationsScreen(gateway: Gateway, showSidebar: (() -> Unit)?, go: (String) -> Unit) {
    val look = LocalLook.current
    var security by rememberSaveable { mutableStateOf(false) }
    val history = gateway.view.history
    val days = history?.days.orEmpty()
    val shown = days.flatMap { it.lines }
    val todos = if (history == null) emptyList() else gateway.view.todos
    val updates = if (history?.isSecurity == false) gateway.view.updates else emptyList()
    val automationFindings = if (history?.isSecurity == false) gateway.view.automationFindings else emptyList()
    val readable = shown.filter { it.canRead }.map { it.id }
    val news = gateway.view.news.takeIf { !LocalCovered.current }
    LifecycleResumeEffect(news) {
        if (news != null) gateway.ask("see_notifications")
        onPauseOrDispose {}
    }
    LaunchedEffect(security) { gateway.ask("history", "on" to true, "security" to security) }
    DisposableEffect(Unit) { onDispose { gateway.ask("history", "on" to false) } }
    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val margin = ReadingColumn.within(maxWidth).margin
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            SettingsBar("Inbox", null, showSidebar = showSidebar, backToThreads = true) {
                if (!security && readable.isNotEmpty()) {
                    IconButton("check-check", "Mark all as read") {
                        gateway.ask("read_notifications", "ids" to readable)
                    }
                }
                if (!security && history?.canClear == true) {
                    IconButton("brush-cleaning", "Clear all") {
                        gateway.ask("clear_notifications", "ids" to readable)
                    }
                }
            }
            WordSegments(
                listOf("All", "Security"), if (security) "Security" else "All",
                Modifier.widthIn(max = 640.dp).padding(horizontal = margin).padding(top = 2.dp, bottom = 10.dp)
            ) { security = it == "Security" }
            LazyColumn(
                Modifier.widthIn(max = 640.dp).fillMaxWidth(),
                contentPadding = PaddingValues(horizontal = margin)
            ) {
                itemsIndexed(todos, key = { _, row -> row.key }) { at, row ->
                    TodoRow(gateway, row, at == 0, at == todos.lastIndex)
                }
                if (todos.isNotEmpty()) item { Spacer(Modifier.height(8.dp)) }
                items(updates, key = { "update-" + it.key }) { UpdateRow(it) }
                if (automationFindings.isNotEmpty()) {
                    item("automations-heading") {
                        Box(Modifier.heightIn(min = Size.row).padding(top = 14.dp, bottom = 2.dp), Alignment.CenterStart) {
                            Text("Automations", Modifier.semantics { heading() }, style = Type.heading, color = look.text)
                        }
                    }
                    items(automationFindings, key = { "finding-" + it.id }) { finding ->
                        AutomationFindingRow(gateway, finding, go)
                    }
                }
                for (day in days) {
                    item {
                        Box(Modifier.heightIn(min = Size.row).padding(top = 14.dp, bottom = 2.dp), Alignment.CenterStart) {
                            Text(day.name, Modifier.semantics { heading() }, style = Type.heading, color = look.text)
                        }
                    }
                    items(day.lines, key = { it.id }) { line -> NotificationRow(gateway, line, go) }
                }
                if (history?.complete == false) item {
                    Spacer(Modifier.height(1.dp))
                    LaunchedEffect(shown.size) { gateway.ask("older_history") }
                }
                if (history?.endsWith != null) item { EmptyLine(history.endsWith) }
            }
        }
    }
}

@Composable
private fun EmptyLine(words: String) {
    Text(words, Modifier.padding(vertical = 12.dp), style = Type.control, color = LocalLook.current.quiet)
}

@Composable
private fun NotificationRow(gateway: Gateway, line: NotificationLine, go: (String) -> Unit) {
    val look = LocalLook.current
    val id = line.id
    val thread = line.thread.orEmpty()
    val security = line.security
    val within = security?.thread.orEmpty()
    val actions = buildList<Pair<String, () -> Unit>> {
        if (line.canRead) add("Mark as read" to { gateway.ask("read_notifications", "ids" to listOf(id)) })
        if (line.canPutBack) add("Mark as unread" to { gateway.act(thread, "unread") })
        if (line.canRestore) add("Restore" to {
            gateway.ask("read_notifications", "ids" to listOf(id))
            gateway.act(thread, "restore")
        })
        if (within.isNotEmpty()) add("Open thread" to { go(within) })
    }
    val open: (() -> Unit)? = when {
        thread.isNotEmpty() -> ({ go(thread) })
        line.takesAClick -> ({ gateway.ask("turn_security", "entry" to id) })
        else -> null
    }
    val short = security?.summary.orEmpty()
    val hasBelow = if (security != null) short.isNotEmpty() else line.within != null || line.words != null
    SwipeRow(
        actions, if (hasBelow) 56.dp else Size.row,
        Modifier.semantics { contentDescription = line.aloud }, open
    ) {
        val unread = line.isUnread
        val tone = line.tone
        val tint = if (tone != null) look.colour(tone) else if (unread) look.text else look.faint
        val isUpdate = line.logo != null
        if (line.logo != null) Icon(line.logo, color = look.quiet) else Icon(line.icon, color = tint)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (isUpdate) NameAndVersion(line.title, line.version, look.thread)
            else Text(
                line.title, style = if (unread) Type.sans(Size.control, FontWeight.SemiBold) else Type.control,
                color = if (unread) look.text else look.thread, maxLines = if (security == null) 1 else 2, overflow = TextOverflow.Ellipsis
            )
            if (security != null && hasBelow) {
                Text(short, style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
            } else if (hasBelow) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (line.within != null) Within(line.within)
                    if (line.words != null) {
                        Text(line.words, style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (security == null && line.detail.isNotEmpty()) Text(line.detail, style = Type.note, color = look.faint)
            Text(line.age, style = Type.note, color = look.faint)
        }
        if (isUpdate) Icon(line.icon, color = look.faint) else StateMark(line.state)
    }
    val proof = security?.proof.orEmpty()
    if (proof.isNotEmpty()) ProofRows(
        proof, security?.hasMore == true, Modifier.padding(top = 4.dp, bottom = 12.dp), RoundedCornerShape(Rounded.card)
    )
}

@Composable
private fun AutomationFindingRow(gateway: Gateway, finding: AutomationFindingLine, go: (String) -> Unit) {
    val look = LocalLook.current
    val id = finding.id
    val thread = finding.thread.orEmpty()
    val isError = finding.isError
    val ownerName = finding.ownerName
    val summary = finding.summary
    val actions = buildList<Pair<String, () -> Unit>> {
        if (finding.canDismiss) {
            add("Dismiss" to { gateway.ask("dismiss_automation_findings", "runs" to listOf(id)) })
        }
        if (thread.isNotEmpty()) add("Open run" to { go(thread) })
    }
    val open: (() -> Unit)? = if (thread.isNotEmpty()) ({ go(thread) }) else null
    SwipeRow(
        actions, 56.dp,
        Modifier.semantics { contentDescription = finding.aloud }, open
    ) {
        Icon(Icons.automations, color = if (isError) look.failed else look.text)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                finding.automationName,
                style = Type.sans(Size.control, FontWeight.SemiBold),
                color = look.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                if (ownerName.isNotEmpty()) Within(ownerName)
                if (summary.isNotEmpty()) {
                    Text(summary, style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
        Text(finding.age, style = Type.note, color = look.faint)
        StateMark(if (isError) RowState.Failed else RowState.Unread)
    }
}

@Composable
internal fun ProofRows(proof: List<Proof>, hasMore: Boolean, modifier: Modifier, shape: Shape) {
    val look = LocalLook.current
    Column(modifier.fillMaxWidth().clip(shape), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        for (its in proof) Column {
            Row(
                Modifier.fillMaxWidth().background(look.raise).padding(horizontal = 12.dp, vertical = 9.dp),
                Arrangement.spacedBy(10.dp), Alignment.CenterVertically
            ) {
                Text(its.name, Modifier.weight(1f), style = Type.mono(Size.note), color = look.text)
                Text(its.word, style = Type.note, color = look.quiet)
            }
            val text = its.text
            if (text.isNotEmpty()) Column(
                Modifier.fillMaxWidth().background(if (look.isDark) look.deep else look.raise).padding(vertical = 6.dp)
            ) {
                for (line in text) {
                    val ground = when (line.mark) {
                        ProofMark.Added -> look.addedRow
                        ProofMark.Removed -> look.removedRow
                        ProofMark.Same -> Color.Transparent
                    }
                    Text(
                        line.text, Modifier.fillMaxWidth().background(ground).padding(horizontal = 12.dp, vertical = 2.dp),
                        style = Type.mono(Size.note), color = look.text
                    )
                }
            }
        }
        if (hasMore) Text(
            "And more files", Modifier.fillMaxWidth().background(look.raise).padding(horizontal = 12.dp, vertical = 9.dp),
            style = Type.note, color = look.quiet
        )
    }
}

@Composable
internal fun SwipeRow(
    actions: List<Pair<String, () -> Unit>>,
    height: Dp,
    modifier: Modifier = Modifier,
    open: (() -> Unit)? = null,
    inside: PaddingValues = PaddingValues(),
    content: @Composable RowScope.() -> Unit
) {
    val look = LocalLook.current
    var menu by remember { mutableStateOf(false) }
    val openMenu = { menu = true }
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
    Box(Modifier.fillMaxWidth().clipToBounds()) {
        if (offset < 0) Row(Modifier.matchParentSize(), horizontalArrangement = Arrangement.End) {
            for ((label, action) in actions) {
                Box(
                    Modifier.width(116.dp).fillMaxHeight().background(look.text).press { choose(action) },
                    contentAlignment = Alignment.Center
                ) { Text(label, style = Type.control, color = look.ink) }
            }
        }
        Row(
            Modifier.fillMaxWidth().offset { IntOffset(offset.roundToInt(), 0) }.background(look.ink)
                .draggable(
                    rememberDraggableState { dragged = ((dragged ?: offset) + it).coerceIn(-width, 0f) },
                    Orientation.Horizontal, enabled = actions.isNotEmpty(),
                    onDragStopped = { velocity ->
                        revealed = (dragged ?: offset) + velocity * 0.2f < -width * 0.5f
                        dragged = null
                    }
                ).press(
                    role = if (open == null) null else Role.Button,
                    longPress = openMenu.takeIf { actions.isNotEmpty() },
                    fades = open != null
                ) {
                    if (revealed) revealed = false else open?.invoke()
                }.then(modifier).heightIn(min = height).padding(inside),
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
