package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun Menu(
    expanded: Boolean,
    dismiss: () -> Unit,
    width: Dp = 268.dp,
    rows: @Composable ColumnScope.() -> Unit
) {
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = dismiss,
        modifier = Modifier.width(width).heightIn(max = 420.dp),
        shape = RoundedCornerShape(Rounded.popup),
        containerColor = LocalLook.current.pop,
        border = BorderStroke(1.dp, LocalLook.current.line),
        tonalElevation = 0.dp,
        shadowElevation = 0.dp,
        content = rows
    )
}

@Composable
fun MenuTitle(words: String) {
    if (words.isNotEmpty()) {
        Text(
            words, style = Type.note, color = LocalLook.current.quiet,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp).semantics { heading() }
        )
    }
}

@Composable
fun MenuChoice(
    name: String,
    about: String = "",
    isOn: Boolean? = null,
    enabled: Boolean = true,
    isDanger: Boolean = false,
    hasMore: Boolean = false,
    icon: (@Composable () -> Unit)? = null,
    action: () -> Unit
) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row).press(enabled, action = action)
            .padding(horizontal = 16.dp, vertical = 5.dp)
            .semantics(mergeDescendants = true) { if (isOn != null) selected = isOn },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        icon?.invoke()
        Column(Modifier.weight(1f)) {
            val color = if (!enabled) look.faint else if (isDanger) look.failed else look.text
            Text(name, style = Type.control, color = color)
            if (about.isNotEmpty()) Text(about, style = Type.note, color = look.quiet)
        }
        if (isOn == true) Icon("check", color = look.text)
        if (hasMore) Icon("chevron-right", 14.dp, look.quiet)
    }
}

@Composable
internal fun SearchField(
    typed: String,
    prompt: String,
    modifier: Modifier = Modifier,
    hasIcon: Boolean = false,
    change: (String) -> Unit
) {
    val look = LocalLook.current
    BasicTextField(
        typed, change,
        modifier.fillMaxWidth().height(Size.row).typingGround()
            .padding(horizontal = 12.dp).semantics { contentDescription = prompt },
        singleLine = true,
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
        textStyle = Type.control.copy(color = look.text),
        cursorBrush = SolidColor(look.text),
        decorationBox = { field ->
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                if (hasIcon) Icon("search")
                Box(Modifier.weight(1f)) {
                    if (typed.isEmpty()) Text(prompt, style = Type.control, color = look.quiet)
                    field()
                }
            }
        }
    )
}

@Composable
fun MenuChoices(all: List<JSONObject>, pick: (JSONObject) -> Unit) {
    var typed by remember { mutableStateOf("") }
    if (all.size > 8) {
        SearchField(typed, "Search", Modifier.padding(horizontal = 8.dp)) { typed = it }
    }
    val shown = if (all.size > 8) all.filter { it.str("name").contains(typed, ignoreCase = true) } else all
    if (shown.isEmpty()) MenuTitle("No matches")
    shown.forEach { row -> MenuChoice(row.str("name")) { pick(row) } }
}
