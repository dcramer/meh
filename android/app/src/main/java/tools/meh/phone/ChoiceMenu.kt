package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun ChoiceMenu(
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
    action: () -> Unit
) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row).press(enabled, action)
            .padding(horizontal = 16.dp, vertical = 5.dp)
            .semantics(mergeDescendants = true) { if (isOn != null) selected = isOn },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Column(Modifier.weight(1f)) {
            Text(name, style = Type.control, color = if (enabled) look.text else look.faint)
            if (about.isNotEmpty()) Text(about, style = Type.note, color = look.quiet)
        }
        if (isOn == true) Icon("check", color = look.text)
    }
}

@Composable
fun Choices(
    all: List<JSONObject>,
    chosen: (JSONObject) -> Boolean = { it.bool("chosen") },
    pick: (JSONObject) -> Unit
) {
    var typed by remember { mutableStateOf("") }
    if (all.size > 8) {
        val look = LocalLook.current
        BasicTextField(
            typed, { typed = it },
            Modifier.fillMaxWidth().padding(horizontal = 8.dp)
                .background(look.raise2, RoundedCornerShape(Rounded.control))
                .padding(12.dp).semantics { contentDescription = "Search" },
            singleLine = true,
            textStyle = Type.control.copy(color = look.text),
            cursorBrush = SolidColor(look.text),
            decorationBox = { field ->
                Box {
                    if (typed.isEmpty()) Text("Search", style = Type.control, color = look.quiet)
                    field()
                }
            }
        )
    }
    val shown = if (all.size > 8) all.filter { it.str("name").contains(typed, ignoreCase = true) } else all
    if (all.isNotEmpty() && shown.isEmpty()) MenuTitle("No matches")
    shown.forEach { row ->
        MenuChoice(row.str("name"), row.str("about"), chosen(row), !row.bool("refused")) { pick(row) }
    }
}

@Composable
fun ModelMenu(models: JSONObject, choose: (String, JSONObject) -> Unit) {
    val look = LocalLook.current
    var expanded by remember { mutableStateOf(false) }
    val effort = models.str("effort")
    fun select(profile: String, pick: JSONObject) {
        expanded = false
        pick.obj("choice")?.let { choose(profile, it) }
    }

    Box {
        Row(
            Modifier.height(Size.row).press { expanded = true }
                .semantics { contentDescription = "Model ${models.str("said")}" },
            horizontalArrangement = Arrangement.spacedBy(7.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                models.str("name"), Modifier.weight(1f, fill = false), style = Type.control,
                color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis
            )
            if (effort.isNotEmpty()) Text(effort, style = Type.control, color = look.quiet, maxLines = 1)
            Icon("chevron-down", 12.dp)
        }
        ChoiceMenu(expanded, { expanded = false }) {
            models.rows("sections").forEach { section ->
                val profile = section.str("profile")
                MenuTitle(section.str("name"))
                val refused = section.str("refused")
                if (refused.isNotEmpty()) {
                    MenuChoice(refused, enabled = false) {}
                } else {
                    Choices(section.rows("front")) { select(profile, it) }
                    val more = section.rows("more")
                    if (more.isNotEmpty()) {
                        var opened by remember(profile) { mutableStateOf(false) }
                        MenuChoice("More models") { opened = !opened }
                        if (opened) Choices(more) { select(profile, it) }
                    }
                }
            }
            val efforts = models.rows("efforts")
            if (efforts.isNotEmpty()) {
                MenuTitle("Effort")
                Choices(efforts) { select(models.str("profile"), it) }
            }
        }
    }
}
