package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun ThreadScreen(gateway: Gateway, thread: String, trail: Trail, showSidebar: (() -> Unit)?) {
    val look = LocalLook.current
    val info = gateway.info(thread)
    val waiting = gateway.pageWaiting[thread] ?: "loading"
    val next = if (gateway.answered[thread] == true) gateway.needsYou.firstOrNull { it != thread } else null
    val trouble = gateway.trouble
    val livesAway = if (info != null && !info.bool("is_there")) {
        "${info.str("worker_name")} is ${info.str("worker_state").lowercase()}, and this conversation lives there"
    } else null
    val away = when {
        gateway.standing == "offline" -> "Can't reach ${gateway.name.ifEmpty { "your gateway" }}"
        waiting != "offline" && livesAway != null -> "$livesAway."
        else -> null
    }
    val asking = info?.bool("question") == true || gateway.hasQueue
    val joined = asking && waiting == "no" && trouble == null && next == null && away == null
    LaunchedEffect(thread, joined) { gateway.ask("join", "on" to joined) }

    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val column = ReadingColumn.within(maxWidth)
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            TopBar(gateway, thread, trail, column, showSidebar)
            Box(Modifier.fillMaxWidth().weight(1f)) {
                PageView(gateway)
                when (waiting) {
                    "loading" -> Cover(null)
                    "gone" -> Cover("This thread was deleted.")
                    "offline" -> Cover(livesAway?.let { "$it. It'll open once ${info?.str("worker_name")} is back." })
                }
            }
            Column(Modifier.widthIn(max = ReadingColumn.reading + column.margin * 2).fillMaxWidth()) {
                if (trouble != null) TroubleBar(trouble, column) { gateway.trouble = null }
                if (next != null) {
                    NextBar(gateway.info(next)?.str("title").orEmpty(), column) {
                        gateway.answered.remove(thread)
                        trail.open(next)
                    }
                }
                if (away != null) {
                    Row(
                        Modifier.padding(horizontal = column.margin, vertical = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Icon("unplug")
                        Text(away, style = Type.control, color = look.quiet)
                    }
                }
                ThreadComposer(gateway, thread, joined)
            }
        }
    }
}

@Composable
private fun TopBar(
    gateway: Gateway,
    thread: String,
    trail: Trail,
    column: ReadingColumn,
    showSidebar: (() -> Unit)?
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val inset = column.margin - (Size.row - Size.icon) / 2
    val left = if (showSidebar == null) column.margin else inset
    Row(
        Modifier.fillMaxWidth().height(Size.bar).padding(start = left, end = inset),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (showSidebar != null) IconButton("panel-left", "Show the sidebar", action = showSidebar)
        val info = gateway.info(thread) ?: return@Row
        val parent = info.str("parent")
        val within = info.str("parent_title")
        val opensParent = parent.isNotEmpty() && within.isNotEmpty()
        val title = info.str("title")
        val pr = info.obj("pr")
        val words = if (opensParent) {
            Modifier.press { trail.open(parent) }.semantics { contentDescription = "$title, in $within" }
        } else Modifier.semantics(mergeDescendants = true) { heading() }
        Column(
            Modifier.weight(1f).fillMaxHeight().then(words),
            verticalArrangement = Arrangement.spacedBy(1.dp, Alignment.CenterVertically)
        ) {
            Text(title, style = Type.barTitle, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Row(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(Modifier.weight(1f, fill = false)) {
                    if (opensParent) Within(within) else BesideTitle(info.str("project_icon"), info.str("project_name"))
                }
                if (gateway.state.optInt("workers") > 1 || !info.bool("online")) {
                    val name = info.str("worker_name")
                    val device = if (info.bool("online")) name else "$name, ${info.str("worker_state").lowercase()}"
                    BesideTitle(info.str("worker_icon"), device)
                }
                if (pr != null) PullRequestNumber(pr)
            }
        }
        IconButton("file", "Changes and files", trail.panel?.str("panel")?.let { it != "screen" } == true) {
            focus.clearFocus()
            trail.panel = if (trail.panel == null || trail.panel?.str("panel") == "screen") {
                json("thread" to thread, "panel" to "changes")
            } else null
        }
        Box {
            var expanded by remember(thread) { mutableStateOf(false) }
            IconButton("ellipsis", "More") { expanded = true }
            ThreadMenu(gateway, thread, expanded) { expanded = false }
        }
    }
}

@Composable
private fun BesideTitle(icon: String, words: String) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(icon, 12.dp, look.faint)
        Text(words, style = Type.besideTitle, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun PullRequestNumber(pr: JSONObject) {
    Row(
        Modifier.clearAndSetSemantics { contentDescription = pr.str("says") },
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        PullRequestIcon(pr)
        Text(
            "#${pr.str("number")}", style = Type.besideTitle.copy(fontFeatureSettings = "tnum"),
            color = LocalLook.current.quiet, maxLines = 1
        )
    }
}

@Composable
private fun Cover(words: String?) {
    val look = LocalLook.current
    Box(
        Modifier.fillMaxSize().background(look.ink).pointerInput(Unit) { detectTapGestures {} },
        contentAlignment = Alignment.Center
    ) {
        if (words != null) {
            Text(
                words, Modifier.widthIn(max = 440.dp).padding(horizontal = 32.dp),
                style = Type.reading, color = look.quiet, textAlign = TextAlign.Center
            )
        }
    }
}

@Composable
private fun ThreadBar(column: ReadingColumn, action: (() -> Unit)? = null, content: @Composable RowScope.() -> Unit) {
    val look = LocalLook.current
    val button = if (action != null) Modifier.press(action = action) else Modifier
    Row(
        Modifier.fillMaxWidth().padding(horizontal = column.besideGround).padding(top = 6.dp)
            .background(look.raise, RoundedCornerShape(Rounded.card))
            .then(button).heightIn(min = Size.row)
            .padding(horizontal = column.bleed, vertical = if (action == null) column.bleed else 0.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = if (action == null) Alignment.Top else Alignment.CenterVertically,
        content = content
    )
}

@Composable
private fun NextBar(title: String, column: ReadingColumn, action: () -> Unit) {
    val look = LocalLook.current
    ThreadBar(column, action) {
        StateMark("needs_you")
        Text("Next", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
        Text(
            title, Modifier.weight(1f), style = Type.control, color = look.quiet,
            maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        Icon("arrow-right")
    }
}

@Composable
private fun TroubleBar(words: String, column: ReadingColumn, dismiss: () -> Unit) {
    ThreadBar(column) {
        Box(Modifier.weight(1f)) { FailedLine(words) }
        Text("Hide", Modifier.press(action = dismiss), style = Type.control, color = LocalLook.current.quiet)
    }
}
