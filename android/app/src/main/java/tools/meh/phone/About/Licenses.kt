package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

@Composable
internal fun LicensesScreen(back: () -> Unit) {
    val look = LocalLook.current
    var typed by rememberSaveable { mutableStateOf("") }
    var open by rememberSaveable { mutableStateOf(listOf<Int>()) }
    val found by produceState<JSONObject?>(null, typed) {
        value = withContext(Dispatchers.Default) {
            Native.credits(JSONObject().put("for", "licenses").put("search", typed))
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val margin = ReadingColumn.within(maxWidth).margin
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            SettingsBar("Licenses", back)
            BasicTextField(
                typed, { typed = it },
                Modifier.widthIn(max = 640.dp).fillMaxWidth().padding(horizontal = margin).padding(top = 8.dp, bottom = 16.dp)
                    .height(Size.row).background(look.raise2, RoundedCornerShape(Rounded.control))
                    .padding(horizontal = 12.dp).semantics { contentDescription = "Search packages" },
                textStyle = Type.control.copy(color = look.text),
                cursorBrush = SolidColor(look.text),
                singleLine = true,
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                decorationBox = { field ->
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Icon("search")
                        Box(contentAlignment = Alignment.CenterStart) {
                            if (typed.isEmpty()) Text(found?.str("prompt").orEmpty(), style = Type.control, color = look.quiet)
                            field()
                        }
                    }
                }
            )
            val groups = found?.rows("groups") ?: return@Column
            LazyColumn(
                Modifier.widthIn(max = 640.dp).fillMaxWidth().weight(1f).imePadding(),
                contentPadding = PaddingValues(start = margin, end = margin, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp)
            ) {
                if (groups.isEmpty()) item { Text("No matches.", style = Type.control, color = look.quiet) }
                for (group in groups) {
                    val packages = group.rows("packages")
                    item(group.str("name")) {
                        Text(group.str("name"), Modifier.padding(top = 8.dp, bottom = 10.dp).semantics { heading() },
                            style = Type.heading, color = look.text)
                    }
                    itemsIndexed(packages, { _, it -> it.getInt("package") }) { at, it ->
                        val id = it.getInt("package")
                        val top = if (at == 0) Rounded.popup else 0.dp
                        val bottom = if (at == packages.lastIndex) Rounded.popup else 0.dp
                        Column(Modifier.clip(RoundedCornerShape(top, top, bottom, bottom)).background(look.panel)) {
                            val isOpen = id in open
                            PackageRow(it, isOpen) { open = if (isOpen) open - id else open + id }
                            if (isOpen) License(id)
                        }
                    }
                    item(group.str("name") + " ends") { Spacer(Modifier.height(14.dp)) }
                }
            }
        }
    }
}

@Composable
private fun PackageRow(it: JSONObject, isOpen: Boolean, action: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).press(action = action)
            .semantics { stateDescription = if (isOpen) "Open" else "Closed" }
            .padding(horizontal = 16.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically
    ) {
        val name = buildAnnotatedString {
            withStyle(SpanStyle(look.text, fontWeight = FontWeight.SemiBold)) { append(it.str("name")) }
            append("  " + it.str("version"))
        }
        Text(name, Modifier.weight(1f), style = Type.control, color = look.quiet)
        Text(it.str("license"), Modifier.widthIn(max = 120.dp), style = Type.note, color = look.quiet, textAlign = TextAlign.End)
        Icon("chevron-right", 14.dp, modifier = Modifier.rotate(if (isOpen) 90f else 0f))
    }
}

@Composable
private fun License(id: Int) {
    val look = LocalLook.current
    val its = remember(id) { Native.credits(JSONObject().put("for", "license").put("package", id)) }
    Column(Modifier.padding(start = 16.dp, end = 16.dp, top = 2.dp, bottom = 16.dp), Arrangement.spacedBy(28.dp)) {
        if (!its.isNull("note")) Text(its.str("note"), style = Type.control, color = look.text)
        for (text in its.strings("texts")) Text(text, style = Type.note.copy(lineHeight = 18.sp), color = look.quiet)
    }
}
