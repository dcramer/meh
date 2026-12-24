package tools.meh.phone

import android.text.format.DateFormat
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.util.Date
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun ThreadScreen(gateway: Gateway, choosing: Choosing, thread: String, trail: Trail, showSidebar: (() -> Unit)?) {
    val look = LocalLook.current
    val info = gateway.info(thread)
    val waiting = gateway.pageWaiting[thread] ?: "loading"
    val next = if (gateway.answered[thread] == true) gateway.needsYou.firstOrNull { it != thread } else null
    val livesAway = if (info != null && !info.bool("is_there")) {
        "${info.str("worker_name")} is ${info.str("worker_state").lowercase()}, and this conversation lives there"
    } else null
    val away = if (waiting != "offline" && livesAway != null) "$livesAway." else null
    DisposableEffect(choosing) { onDispose { choosing.pane = null } }
    BackHandler(gateway.canDismiss && !LocalCovered.current) { gateway.ask("dismiss") }

    BoxWithConstraints(
        Modifier.fillMaxSize().background(look.ink).onGloballyPositioned { choosing.pane = it.boundsInRoot() }
    ) {
        val column = ReadingColumn.within(maxWidth)
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            TopBar(gateway, choosing, thread, trail, column, showSidebar)
            Box(Modifier.fillMaxWidth().weight(1f)) {
                PageView(gateway)
                when (waiting) {
                    "loading" -> Cover(null)
                    "gone" -> Cover("This thread was deleted.")
                    "offline" -> Cover(livesAway?.let { "$it. It'll open once ${info?.str("worker_name")} is back." })
                }
            }
            Column(Modifier.widthIn(max = ReadingColumn.reading + column.margin * 2).fillMaxWidth()) {
                ThreadNews(gateway, column)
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
                if (info != null && !info.isNull("usage_says")) {
                    UsageLine(info.str("usage_says"), column) { gateway.showsUsage = info.str("profile") }
                }
                if (info?.bool("expired") == true) {
                    Box(Modifier.padding(horizontal = column.margin, vertical = column.besideGround)) {
                        PlainButton("Continue in a new thread") {
                            gateway.keepDrafts()
                            gateway.ask("continue", "thread" to thread)
                        }
                    }
                } else key(thread) { ThreadComposer(gateway, thread, column) }
            }
        }
    }
}

@Composable
private fun ThreadComposer(gateway: Gateway, thread: String, column: ReadingColumn) {
    val info = gateway.info(thread)
    val agent = info?.str("agent").orEmpty().ifEmpty { "the agent" }
    val prompt = when {
        info == null -> "Reply"
        !info.isNull("goes_out_at_ms") -> {
            val time = DateFormat.getTimeFormat(gateway.context).format(Date(info.getLong("goes_out_at_ms")))
            "Reply. It'll go out at $time"
        }
        info.bool("question") -> "Answer $agent"
        else -> "Reply to $agent"
    }
    val stoppable = info?.bool("stoppable") == true
    var sending by remember { mutableStateOf(false) }
    var justSent by remember { mutableStateOf(false) }
    var stopping by remember(stoppable) { mutableStateOf(false) }

    fun send() {
        if (sending) return
        sending = true
        justSent = true
        gateway.scope.launch {
            delay(500)
            justSent = false
        }
        gateway.scope.launch {
            try {
                gateway.send(thread, json("ask" to "say", "thread" to thread))
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                gateway.trouble = error.message
            } finally {
                sending = false
                gateway.shotAnswered = true
            }
        }
    }

    if (gateway.shotSay != null && gateway.loaded && gateway.pageWaiting[thread] == "no") {
        LaunchedEffect(Unit) {
            if (!gateway.shotAnswered) {
                gateway.type(thread, gateway.shotSay)
                send()
            }
        }
    }
    LaunchedEffect(stopping) {
        if (stopping) {
            delay(5000)
            stopping = false
        }
    }
    val stop = if (!stoppable || sending) null else Stop(justSent || stopping) {
        stopping = true
        gateway.act(thread, "stop")
    }
    Composer(gateway, thread, prompt, column, canSend = !sending, most = 6, stop = stop, send = ::send)
}

@Composable
private fun TopBar(
    gateway: Gateway,
    choosing: Choosing,
    thread: String,
    trail: Trail,
    column: ReadingColumn,
    showSidebar: (() -> Unit)?
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val inset = column.margin - (Size.row - Size.iconAlone) / 2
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
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(Modifier.weight(1f, fill = false)) {
                    if (opensParent) Within(within) else BesideTitle(info.str("project_icon"), info.str("project_name"))
                }
                val profileName = info.str("profile_name")
                val profileIcon = info.str("profile_icon")
                if (profileName.isNotEmpty() && profileIcon.isNotEmpty()) {
                    BesideTitle(profileIcon, profileName)
                }
                if (gateway.state.optInt("workers") > 1 || !info.bool("online")) {
                    val name = info.str("worker_name")
                    val device = if (info.bool("online")) name else "$name, ${info.str("worker_state").lowercase()}"
                    BesideTitle(info.str("worker_icon"), device)
                }
                if (pr != null) PullRequestNumber(pr)
            }
        }
        val isNew = gateway.hasSomethingNew(thread)
        Box {
            IconButton("file", if (isNew) "Overview, something new" else "Overview", trail.panel != null) {
                focus.clearFocus()
                if (trail.panelPage == "list" && trail.panel != null) trail.closePanel() else trail.lists()
            }
            if (isNew) Dot(look.news, Modifier.align(Alignment.TopEnd).padding(top = 8.dp, end = 8.dp))
        }
        Box {
            var expanded by remember(thread) { mutableStateOf(false) }
            IconButton("ellipsis", "More") { expanded = true }
            ThreadMenu(gateway, choosing, thread, expanded) { expanded = false }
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
            pr.str("words"), style = Type.besideTitle.copy(fontFeatureSettings = "tnum"),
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
private fun UsageLine(words: String, column: ReadingColumn, action: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row).press(action = action).padding(horizontal = column.margin),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon("gauge")
        Text(words, style = Type.control, color = LocalLook.current.quiet)
    }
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
