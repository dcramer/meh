package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import org.json.JSONObject

fun Gateway.act(thread: String, action: String, vararg pairs: Pair<String, Any?>) {
    ask("tell", "thread" to thread, "command" to json("do" to action, *pairs))
}

class Act(val name: String, val icon: String, val act: () -> Unit)

class Acts(private val gateway: Gateway) {
    var renaming by mutableStateOf<String?>(null)
    var archiving by mutableStateOf<Pair<String, JSONObject>?>(null)

    fun on(thread: String, info: JSONObject): List<List<Act>> {
        val pinned = info.bool("pinned")
        val asks = info.obj("asks_to_archive")
        val marks = info.obj("marks")
        val space = info.obj("space")
        val isBelow = info.str("parent_title").isNotEmpty() && !info.bool("expired")
        val often = listOfNotNull(
            if (info.bool("stoppable")) Act("Stop", "stop") { gateway.act(thread, "stop") } else null,
            if (space == null) Act(if (pinned) "Unpin" else "Pin", "pin") {
                gateway.act(thread, "pin", "pinned" to !pinned)
            } else null,
            marks?.let { Act(it.str("words"), it.str("icon")) { gateway.act(thread, it.str("do")) } },
            if (space == null) Act("Rename", "pencil") { renaming = thread } else null,
            if (info.bool("can_set_goal")) Act("Set a goal", "target") { gateway.setGoal(thread) } else null,
            if (isBelow) Act("Make top-level", "corner-left-up") { gateway.act(thread, "detach") } else null
        )
        val isChat = info.str("project_icon") == "message-circle"
        val projectId = info.str("project")
        val projectName = info.str("project_name")
        val projectAct = if (!isChat && projectId.isNotEmpty() && projectName.isNotEmpty()) {
            listOf(Act("New thread in $projectName", "square-pen") {
                gateway.lastProject = projectId
                gateway.ask("compose", "project" to projectId)
                gateway.startOver = projectId
            })
        } else null
        val away = when {
            info.bool("expired") || space?.bool("has_begun") == false -> null
            info.bool("archived") -> Act("Restore", "archive-restore") { gateway.act(thread, "restore") }
            asks == null -> Act("Archive", "archive") { gateway.act(thread, "archive") }
            else -> Act("Archive…", "archive") { archiving = thread to asks }
        }
        return listOfNotNull(often.ifEmpty { null }, projectAct, away?.let(::listOf))
    }
}

@Composable
fun ThreadMenu(gateway: Gateway, acts: Acts, thread: String, expanded: Boolean, dismiss: () -> Unit) {
    val info = gateway.info(thread) ?: return
    Menu(expanded, dismiss, 220.dp) {
        val pr = info.obj("pr")
        val pulls = pr?.rows("each").orEmpty()
        var showsPulls by remember(thread, expanded) { mutableStateOf(false) }
        if (pr != null && pulls.size > 1) {
            if (!showsPulls) {
                MenuChoice(pr.str("says"), icon = { PullRequestIcon(pr, 16.dp) }) { showsPulls = true }
            } else {
                MenuChoice("Back", icon = { Icon("chevron-left", 16.dp) }) { showsPulls = false }
                for (one in pulls) MenuChoice(one.str("title"), aboutPull(one), icon = { PullRequestIcon(one, 16.dp) }) {
                    dismiss()
                    gateway.ask("open_link", "url" to one.str("url"))
                }
                return@Menu
            }
            MenuLine()
        }
        acts.on(thread, info).forEachIndexed { at, group ->
            if (at > 0) MenuLine()
            for (one in group) MenuChoice(one.name, icon = { Icon(one.icon, 16.dp) }) {
                dismiss()
                one.act()
            }
        }
    }
}

@Composable
private fun MenuLine() {
    Spacer(Modifier.fillMaxWidth().height(1.dp).background(LocalLook.current.line))
}

fun aboutPull(pull: JSONObject) = "#${pull.str("number")} · ${pull.str("status")}"

@Composable
fun Asking(gateway: Gateway, acts: Acts) {
    val look = LocalLook.current
    val isGone = listOfNotNull(acts.renaming, acts.archiving?.first).any { gateway.info(it) == null }
    LaunchedEffect(isGone) {
        if (isGone) {
            acts.renaming = null
            acts.archiving = null
        }
    }
    if (isGone) return
    acts.renaming?.let { thread ->
        val old = gateway.info(thread)?.str("title").orEmpty()
        var title by remember(thread) { mutableStateOf(old) }
        ConfirmAction(
            "Rename this thread", "Rename", { acts.renaming = null }, {
                val next = title.trim()
                if (next.isNotEmpty() && next != old) gateway.act(thread, "rename", "title" to next)
                acts.renaming = null
            }
        ) {
            val focus = remember { FocusRequester() }
            BasicTextField(
                title, { title = it },
                Modifier.fillMaxWidth().background(look.raise2, RoundedCornerShape(Rounded.control))
                    .padding(12.dp).focusRequester(focus).semantics { contentDescription = "Title" },
                textStyle = Type.control.copy(color = look.text),
                singleLine = true, cursorBrush = SolidColor(look.text)
            )
            LaunchedEffect(Unit) { focus.requestFocus() }
        }
    }
    acts.archiving?.let { (thread, asks) ->
        ConfirmAction(
            asks.str("title"), asks.str("button"), { acts.archiving = null }, {
                gateway.act(thread, "archive")
                acts.archiving = null
            }
        ) {
            Text(asks.str("text"), style = Type.reading, color = look.quiet)
        }
    }
}

@Composable
fun ConfirmAction(
    title: String, button: String, dismiss: () -> Unit, confirm: () -> Unit, content: @Composable () -> Unit
) {
    val look = LocalLook.current
    Dialog(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().background(look.pop, RoundedCornerShape(Rounded.popup)).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Text(title, style = Type.barTitle, color = look.text)
            content()
            Row(
                Modifier.align(Alignment.End),
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Box(Modifier.height(Size.row).press(action = dismiss).padding(horizontal = 12.dp), Alignment.Center) {
                    Text("Cancel", style = Type.control, color = look.quiet)
                }
                Box(
                    Modifier.height(Size.row).background(look.text, RoundedCornerShape(Rounded.control))
                        .press(action = confirm).padding(horizontal = 14.dp), Alignment.Center
                ) {
                    Text(button, style = Type.control, color = look.ink)
                }
            }
        }
    }
}
