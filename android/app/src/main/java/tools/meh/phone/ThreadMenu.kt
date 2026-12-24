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
    trouble = null
    ask("tell", "thread" to thread, "command" to json("do" to action, *pairs))
}

@Composable
fun ThreadMenu(
    gateway: Gateway,
    choosing: Choosing,
    thread: String,
    expanded: Boolean,
    dismiss: () -> Unit
) {
    val info = gateway.info(thread) ?: return
    var renaming by remember(thread) { mutableStateOf(false) }
    var archiving by remember(thread) { mutableStateOf<JSONObject?>(null) }

    Menu(expanded, dismiss, 220.dp) {
        val pr = info.obj("pr")
        val pulls = pr?.rows("each").orEmpty()
        var showsPulls by remember(thread, expanded) { mutableStateOf(false) }
        if (pr != null && pulls.size > 1) {
            if (pr.bool("is_many") && !showsPulls) {
                MenuChoice(pr.str("says"), icon = { PullRequestIcon(pr) }) { showsPulls = true }
            } else {
                if (showsPulls) MenuChoice("Back", icon = { Icon("chevron-left", 16.dp) }) { showsPulls = false }
                pulls.forEach { one ->
                    val about = "#${one.str("number")} · ${one.str("status")}"
                    MenuChoice(one.str("title"), about, icon = { PullRequestIcon(one) }) {
                        dismiss()
                        gateway.ask("open_link", "url" to one.str("url"))
                    }
                }
            }
            if (showsPulls) return@Menu
            Spacer(Modifier.fillMaxWidth().height(1.dp).background(LocalLook.current.line))
        }
        if (info.bool("stoppable")) {
            MenuChoice("Stop") {
                dismiss()
                gateway.act(thread, "stop")
            }
        }
        val pinned = info.bool("pinned")
        MenuChoice(if (pinned) "Unpin" else "Pin") {
            dismiss()
            gateway.act(thread, "pin", "pinned" to !pinned)
        }
        info.obj("marks")?.let { marks ->
            MenuChoice(marks.str("words")) {
                dismiss()
                gateway.act(thread, marks.str("do"))
            }
        }
        MenuChoice("Rename") {
            dismiss()
            renaming = true
        }
        val profileId = info.str("profile")
        val profileSays = info.str("profile_says")
        val profileIcon = info.str("profile_icon")
        val modelMenu = gateway.models.obj(thread)
        val modelName = info.str("model_name")
        if (profileSays.isNotEmpty() || modelMenu != null || modelName.isNotEmpty()) {
            Spacer(Modifier.fillMaxWidth().height(1.dp).background(LocalLook.current.line))
        }
        if (profileSays.isNotEmpty()) {
            val canOpen = gateway.state.rows("profiles").any { it.str("id") == profileId }
            val icon: (@Composable () -> Unit)? = profileIcon.takeIf { it.isNotEmpty() }?.let { { Icon(it, 16.dp) } }
            MenuChoice("Profile", profileSays, enabled = canOpen, icon = icon) {
                dismiss()
                gateway.showsUsage = profileId
            }
        }
        if (modelMenu != null) {
            MenuChoice(modelMenu.str("name"), modelMenu.str("says")) {
                dismiss()
                choosing.openModel(thread)
            }
        } else if (modelName.isNotEmpty()) {
            MenuChoice("Model", modelName, enabled = false) {}
        }
        val hasExpired = info.bool("expired")
        if (!hasExpired) Spacer(Modifier.fillMaxWidth().height(1.dp).background(LocalLook.current.line))
        if (hasExpired) Unit else if (info.bool("archived")) {
            MenuChoice("Restore") {
                dismiss()
                gateway.act(thread, "restore")
            }
        } else {
            val asks = info.obj("asks_to_archive")
            MenuChoice(if (asks == null) "Archive" else "Archive…") {
                dismiss()
                if (asks == null) gateway.act(thread, "archive") else archiving = asks
            }
        }
    }
    val look = LocalLook.current
    if (renaming) {
        val old = info.str("title")
        var title by remember { mutableStateOf(old) }
        ConfirmAction(
            "Rename this thread", "Rename", { renaming = false }, {
                val next = title.trim()
                if (next.isNotEmpty() && next != old) gateway.act(thread, "rename", "title" to next)
                renaming = false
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
    archiving?.let { asks ->
        ConfirmAction(
            asks.str("title"), asks.str("button"), { archiving = null }, {
                gateway.act(thread, "archive")
                archiving = null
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
