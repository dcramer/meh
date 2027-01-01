package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

internal enum class DialogWeight { Main, Danger, SubtleDanger, Plain, Quiet }

@Composable
internal fun DialogSheet(
    title: String,
    dismiss: () -> Unit,
    subtitle: String = "",
    badge: String = "",
    isDanger: Boolean = false,
    scrolls: Boolean = true,
    back: (() -> Unit)? = null,
    footer: (@Composable () -> Unit)? = null,
    content: (@Composable ColumnScope.() -> Unit)? = null
) {
    Sheet(dismiss, fits = true, back = back) {
        DialogParts(title, subtitle, badge, isDanger, scrolls, back, footer, content)
    }
}

@Composable
private fun ColumnScope.DialogParts(
    title: String,
    subtitle: String,
    badge: String,
    isDanger: Boolean,
    scrolls: Boolean,
    back: (() -> Unit)?,
    footer: (@Composable () -> Unit)?,
    content: (@Composable ColumnScope.() -> Unit)?
) {
    val look = LocalLook.current
    val scrollsTitle = if (content == null) {
        Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())
    } else {
        Modifier
    }
    Row(
        scrollsTitle.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        if (back != null) {
            IconButton("chevron-left", "Back", action = back)
        } else if (badge.isNotEmpty()) {
            val (ground, ink) = if (isDanger) look.failed.copy(alpha = 0.14f) to look.failed else look.raise2 to look.text
            Box(Modifier.size(40.dp).background(ground, RoundedCornerShape(Rounded.control)), Alignment.Center) {
                Icon(badge, 18.dp, ink)
            }
        }
        Column(Modifier.weight(1f).align(Alignment.CenterVertically), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, Modifier.semantics { heading() }, style = Type.dialogTitle, color = look.text)
            if (subtitle.isNotEmpty()) {
                Text(subtitle, style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
    if (content != null) {
        val body = Modifier.weight(1f, fill = false).fillMaxWidth()
        val inside = if (scrolls) body.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp) else body
        Column(inside, verticalArrangement = Arrangement.spacedBy(12.dp), content = content)
    }
    if (footer != null) {
        Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 16.dp)) { footer() }
    } else {
        Spacer(Modifier.height(16.dp))
    }
}

@Composable
internal fun DialogButtons(apart: (@Composable () -> Unit)? = null, buttons: @Composable RowScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        apart?.invoke()
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), content = buttons)
    }
}

@Composable
internal fun DialogButton(
    words: String, weight: DialogWeight, modifier: Modifier = Modifier, isOn: Boolean = true, action: () -> Unit
) {
    val look = LocalLook.current
    val isQuiet = weight == DialogWeight.Quiet
    val (ground, ink) = if (!isOn) (if (isQuiet) look.pop else look.button) to look.faint else when (weight) {
        DialogWeight.Main -> look.main to look.ink
        DialogWeight.Danger -> look.danger to look.onDanger
        DialogWeight.SubtleDanger -> look.failed.copy(alpha = 0.11f) to look.failed
        DialogWeight.Plain -> look.button to look.text
        DialogWeight.Quiet -> look.pop to look.quiet
    }
    val isMain = weight == DialogWeight.Main || weight == DialogWeight.Danger
    Box(
        modifier.heightIn(min = Size.row)
            .background(ground, RoundedCornerShape(Rounded.control))
            .press(isOn, action = action).padding(horizontal = 14.dp, vertical = 8.dp),
        Alignment.Center
    ) {
        Text(
            words, style = Type.sans(Size.control, if (isMain) FontWeight.SemiBold else FontWeight.Normal), color = ink,
            textAlign = TextAlign.Center, maxLines = 2, overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
fun ConfirmAction(
    title: String,
    button: String,
    dismiss: () -> Unit,
    confirm: () -> Unit,
    leading: (@Composable () -> Unit)? = null,
    removes: Boolean = false,
    confirmEnabled: Boolean = true,
    content: (@Composable () -> Unit)? = null
) {
    DialogSheet(
        title, dismiss, badge = if (removes) "trash" else "", isDanger = removes,
        footer = {
            DialogButtons(leading) {
                DialogButton("Cancel", DialogWeight.Plain, Modifier.weight(1f), action = dismiss)
                val weight = if (removes) DialogWeight.Danger else DialogWeight.Main
                DialogButton(button, weight, Modifier.weight(1f), confirmEnabled, confirm)
            }
        },
        content = content?.let { { it() } }
    )
}
