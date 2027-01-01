package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@Composable
internal fun Themes(gateway: Gateway, dismiss: () -> Unit) {
    val look = LocalLook.current
    var typed by rememberSaveable { mutableStateOf("") }
    val groups = remember(typed) {
        val (dark, light) = Theme.entries.filter { it != Theme.system }.partition { Look.of(it, true).isDark }
        val all = listOf("" to listOf(Theme.system), "Dark" to dark, "Light" to light)
        all.map { (name, themes) ->
            name to themes.filter { "${it.label} $name".contains(typed.trim(), ignoreCase = true) }
        }.filter { it.second.isNotEmpty() }
    }
    Sheet(dismiss) {
        BasicTextField(
            typed, { typed = it },
            Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 8.dp)
                .height(Size.row).typingGround()
                .padding(horizontal = 12.dp).semantics { contentDescription = "Search themes" },
            textStyle = Type.control.copy(color = look.text),
            cursorBrush = SolidColor(look.text),
            singleLine = true,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
            decorationBox = { field ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (typed.isEmpty()) Text("Search themes", style = Type.control, color = look.quiet)
                    field()
                }
            }
        )
        LazyColumn(contentPadding = PaddingValues(start = 8.dp, end = 8.dp, bottom = 16.dp)) {
            if (groups.isEmpty()) item {
                Text("No matches.", Modifier.padding(8.dp), style = Type.control, color = look.quiet)
            }
            for ((name, themes) in groups) {
                if (name.isNotEmpty()) item {
                    Text(
                        name, Modifier.padding(start = 8.dp, top = 12.dp, bottom = 4.dp).semantics { heading() },
                        style = Type.sans(Size.note, FontWeight.SemiBold), color = look.quiet
                    )
                }
                items(themes, key = { it.slug }) { theme ->
                    ThemeChoice(theme, theme == gateway.theme) {
                        gateway.chooseTheme(theme)
                        dismiss()
                    }
                }
            }
        }
    }
}

@Composable
internal fun ThemeMark(theme: Theme) {
    val edge = LocalLook.current.quiet.copy(alpha = 0.45f)
    Row(Modifier.size(18.dp).clip(CircleShape).border(1.dp, edge, CircleShape)) {
        Spacer(Modifier.weight(1f).fillMaxHeight().background(Look.of(theme, true).ink))
        if (theme == Theme.system) Spacer(Modifier.weight(1f).fillMaxHeight().background(Look.of(theme, false).ink))
    }
}

@Composable
private fun ThemeChoice(theme: Theme, chosen: Boolean, choose: () -> Unit) {
    val look = LocalLook.current
    val ground = if (chosen) look.buttonPointedAt.compositeOver(look.pop) else look.pop
    Row(
        Modifier.fillMaxWidth().height(Size.bar.grown).press(action = choose)
            .background(ground, RoundedCornerShape(Rounded.control))
            .padding(horizontal = 8.dp).semantics { selected = chosen },
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Row(Modifier.size(58.dp, 36.dp).clip(RoundedCornerShape(Rounded.control))) {
            SmallWindow(Look.of(theme, true))
            if (theme == Theme.system) SmallWindow(Look.of(theme, false))
        }
        Text(
            theme.label, Modifier.weight(1f), style = if (chosen) Type.sans(Size.control, FontWeight.SemiBold) else Type.control,
            color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        val palette = Look.of(theme, look.isDark)
        Row(horizontalArrangement = Arrangement.spacedBy((-5).dp)) {
            with(palette) {
                for (tint in listOf(failed, needsYou, open, news, added, merged)) {
                    Spacer(Modifier.size(15.dp).background(ground, CircleShape).padding(2.dp).background(tint, CircleShape))
                }
            }
        }
        Icon("check", 14.dp, if (chosen) look.quiet else Color.Transparent)
    }
}

@Composable
private fun RowScope.SmallWindow(look: Look) {
    Row(Modifier.weight(1f).fillMaxHeight().background(look.rail)) {
        Box(Modifier.fillMaxWidth(0.28f).padding(top = 5.dp), contentAlignment = Alignment.TopCenter) {
            Icon(Icons.meh, 10.dp, look.text)
        }
        Column(
            Modifier.fillMaxSize().padding(end = 2.dp, top = 2.dp, bottom = 2.dp)
                .background(look.ink, RoundedCornerShape(Rounded.control - 2.dp)).padding(5.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Spacer(Modifier.fillMaxWidth(0.55f).height(3.dp).background(look.text, CircleShape))
            Spacer(Modifier.fillMaxWidth(0.85f).height(3.dp).background(look.quiet, CircleShape))
            Spacer(Modifier.fillMaxWidth(0.4f).height(3.dp).background(look.needsYou, CircleShape))
        }
    }
}
