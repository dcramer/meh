package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

private const val ASKS = "What should change?"
private const val MOST_LINES = 4

@Composable
internal fun Note(line: NoteLine, picture: LivePicture, modifier: Modifier, send: suspend (String) -> Unit) {
    val look = LocalLook.current
    val focus = remember { FocusRequester() }
    var typed by remember { mutableStateOf(picture.glass.unsaid.let { TextFieldValue(it, TextRange(it.length)) }) }
    var sending by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) { focus.requestFocus() }
    LaunchedEffect(sending) { if (sending > 0) send(typed.text) }
    DisposableEffect(picture) { onDispose { picture.covered = 0 } }
    Column(
        modifier.fillMaxWidth().onSizeChanged { picture.covered = it.height }.padding(8.dp)
            .background(look.pop, RoundedCornerShape(Rounded.card)).padding(8.dp)
    ) {
        Row(Modifier.padding(start = 4.dp, end = 4.dp, bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (line.role.isNotEmpty()) Text(line.role, style = Type.besideTitle, color = look.quiet, maxLines = 1)
            Text(line.name, style = Type.besideTitle, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Row(
            Modifier.background(look.raise2, RoundedCornerShape(Rounded.control)).padding(start = 12.dp),
            verticalAlignment = Alignment.Bottom
        ) {
            BasicTextField(
                typed, {
                    if (it.text != typed.text) picture.does("writes", "text" to it.text)
                    typed = it
                },
                Modifier.weight(1f).heightIn(min = Size.row).padding(vertical = 12.dp).focusRequester(focus)
                    .semantics { contentDescription = ASKS },
                maxLines = MOST_LINES,
                textStyle = Type.reading.copy(color = look.text),
                cursorBrush = SolidColor(look.text),
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                decorationBox = { field ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (typed.text.isEmpty()) Text(ASKS, style = Type.reading, color = look.quiet)
                        field()
                    }
                }
            )
            SendButton(typed.text.isBlank(), isWithin = true) { sending++ }
        }
    }
}
