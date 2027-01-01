package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private fun JSONObject.hasField() = !isNull("ask")

@Composable
fun PanelButtons(on: OnPanel, node: JSONObject, isWide: Boolean = false) {
    val runs = remember(node) {
        node.rows("buttons").fold(emptyList<List<JSONObject>>()) { runs, button ->
            val goesOn = !button.hasField() && runs.lastOrNull()?.last()?.hasField() == false
            if (goesOn) runs.dropLast(1) + listOf(runs.last() + button) else runs + listOf(listOf(button))
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(if (isWide) 8.dp else 10.dp)) {
        for (run in runs) when {
            run.first().hasField() -> FieldWithButton(on, run.first())
            isWide -> run.forEach { PanelButton(on, it, isWide = true) }
            else -> FlowRow(
                horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                run.forEach { PanelButton(on, it) }
            }
        }
    }
}

private fun OnPanel.presses(
    button: JSONObject,
    typed: String? = null,
    taken: () -> Unit = {},
    failed: ((String) -> Unit)? = null
) {
    val link = button.str("link")
    if (link.isNotEmpty()) return gateway.ask("open_link", "url" to link)
    val copy = button.str("copy")
    if (copy.isNotEmpty()) {
        val clipboard = gateway.context.getSystemService(android.content.ClipboardManager::class.java)
        clipboard?.setPrimaryClip(android.content.ClipData.newPlainText("Copied", copy))
        gateway.toast("done", "Copied")
        return
    }
    val prompt = button.obj("prompt")
    if (prompt != null) {
        val source = if (prompt.isNull("source")) null else prompt.str("source").ifEmpty { null }
        return gateway.openPrompt(prompt.str("text"), source)
    }
    val destination = button.str("destination")
    if (destination.isNotEmpty()) return navigate(destination)
    val signIn = button.str("sign_in")
    if (signIn.isNotEmpty()) return gateway.signIn(signIn)
    if (typed?.isBlank() == true) return
    val click = click(button.str("action"))
    if (typed != null) click.put("typed", typed)
    val confirm = button.str("confirm")
    if (confirm.isNotEmpty()) return asks(Question(confirm, button.str("label"), click, taken, failed, danger = button.bool("danger")))
    gateway.clicks(click, taken, failed)
}

@Composable
private fun FieldWithButton(on: OnPanel, button: JSONObject) {
    val focus = LocalFocusManager.current
    val field = button.getJSONObject("ask")
    val initial = field.str("initial")
    var typed by rememberSaveable(initial) { mutableStateOf(initial) }
    var trouble by remember(initial) { mutableStateOf<String?>(null) }
    val send = {
        trouble = null
        on.presses(
            button,
            typed,
            taken = {
                trouble = null
                focus.clearFocus()
                typed = initial
            },
            failed = { trouble = it }
        )
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.weight(1f)) {
                FilterField(field.str("label"), typed, go = { if (!on.isBusy && !on.waits) send() }) {
                    typed = it
                    trouble = null
                }
            }
            PanelButton(on, button, press = send)
        }
        trouble?.let { FailedLine(it) }
    }
}

@Composable
fun PanelButton(
    on: OnPanel, button: JSONObject, isWide: Boolean = false, press: () -> Unit = { on.presses(button) }
) {
    val look = LocalLook.current
    val link = button.str("link")
    val copy = button.str("copy")
    val hasPrompt = button.obj("prompt") != null
    val hasDestination = button.str("destination").isNotEmpty()
    val signsIn = button.str("sign_in").isNotEmpty()
    val isLocal = link.isNotEmpty() || copy.isNotEmpty() || hasPrompt || hasDestination || signsIn
    if (!isLocal && button.str("action").isEmpty()) return
    val primary = button.bool("primary")
    val danger = button.bool("danger")
    val quiet = button.bool("quiet")
    val isOn = isLocal || !on.isBusy
    val icon = button.str("icon")
    if (icon.isNotEmpty()) return IconButton(icon, button.str("label"), action = press)
    val bg = when {
        !isOn && !quiet -> look.button
        danger && primary -> look.danger
        danger && quiet -> androidx.compose.ui.graphics.Color.Transparent
        danger -> look.failed.copy(alpha = 0.11f)
        primary -> look.main
        quiet -> androidx.compose.ui.graphics.Color.Transparent
        else -> look.button
    }
    val fg = when {
        !isOn -> look.faint
        danger && primary -> look.onDanger
        danger -> look.failed
        primary -> look.ink
        quiet -> look.quiet
        else -> look.text
    }
    Box(
        Modifier.then(if (isWide) Modifier.fillMaxWidth() else Modifier).heightIn(min = Size.row.grown)
            .background(bg, RoundedCornerShape(Rounded.control))
            .press(isOn && (isLocal || !on.waits), action = press).padding(horizontal = 14.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center
    ) {
        val weight = when {
            primary -> if (isWide) FontWeight.SemiBold else FontWeight.Medium
            danger -> FontWeight.Medium
            else -> FontWeight.Normal
        }
        Text(
            button.str("label"), color = fg, style = Type.sans(Size.control, weight),
            maxLines = 1, overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
internal fun PanelFooter(on: OnPanel, footer: JSONObject) {
    var showsMore by remember(footer) { mutableStateOf(false) }
    val more = footer.rows("more")
    val apart = footer.obj("apart")
    val isOn = !on.isBusy
    @Composable
    fun RowScope.shown(button: JSONObject) {
        val weight = when {
            button.bool("danger") -> if (button.bool("primary")) DialogWeight.Danger else DialogWeight.SubtleDanger
            button.bool("primary") -> DialogWeight.Main
            button.bool("quiet") -> DialogWeight.Quiet
            else -> DialogWeight.Plain
        }
        DialogButton(button.str("label"), weight, Modifier.weight(1f), isOn) {
            if (!on.waits) on.presses(button)
        }
    }
    Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 16.dp), Arrangement.spacedBy(8.dp)) {
        if (showsMore) for (button in more) {
            Row { shown(button) }
        }
        val buttons = footer.rows("buttons")
        val isApartBelow = apart != null && buttons.size > 1
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (more.isNotEmpty() && !showsMore) {
                DialogButton("More\u2026", DialogWeight.Quiet) { showsMore = true }
            }
            if (apart != null && !isApartBelow) shown(apart)
            for (button in buttons) shown(button)
        }
        if (apart != null && isApartBelow) Row { shown(apart) }
    }
}
