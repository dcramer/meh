package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@Composable
fun FindBar(gateway: Gateway, thread: String, column: ReadingColumn, showSidebar: (() -> Unit)?) {
    val look = LocalLook.current
    val keyboard = LocalSoftwareKeyboardController.current
    val focus = remember { FocusRequester() }
    var words by remember { mutableStateOf("") }
    val finding = gateway.finding
    val canStep = finding?.bool("can_step") == true

    BackHandler(!LocalCovered.current) { gateway.endFind() }
    LaunchedEffect(gateway.findStarts) {
        withFrameNanos {}
        focus.requestFocus()
        keyboard?.show()
    }
    Column(
        Modifier.fillMaxWidth().padding(horizontal = column.margin).padding(top = 6.dp, bottom = column.bottomGap),
        verticalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        if (finding != null && !finding.isNull("note")) {
            Text(finding.str("note"), Modifier.padding(horizontal = 14.dp), style = Type.note, color = look.quiet)
        }
        if (words.isNotBlank()) {
            Row(
                Modifier.heightIn(min = Size.row).press {
                    gateway.jumpsTo = words.trim()
                    gateway.endFind()
                    showSidebar?.invoke()
                }.padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon("search", Size.icon, look.quiet)
                Text("All threads", style = Type.control, color = look.quiet, maxLines = 1)
            }
        }
        Row(
            Modifier.fillMaxWidth().heightIn(min = TalkSize.besideOthers.height)
                .background(look.pop, CircleShape).outlined(CircleShape)
                .padding(start = 14.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            BasicTextField(
                words,
                {
                    words = it
                    gateway.find(thread, it)
                },
                Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = "Find in this thread" },
                singleLine = true,
                textStyle = Type.threadTitle.copy(color = look.text),
                cursorBrush = SolidColor(look.text),
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { gateway.findNext(thread, older = true) })
            ) { field ->
                if (words.isEmpty()) {
                    Text("Find in this thread", color = look.quiet, style = Type.threadTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                field()
            }
            Text(finding?.str("says").orEmpty(), Modifier.padding(horizontal = 6.dp), style = Type.note.copy(fontFeatureSettings = "tnum"), color = look.quiet, maxLines = 1)
            IconButton("chevron-up", "Older match", enabled = canStep) { gateway.findNext(thread, older = true) }
            IconButton("chevron-down", "Newer match", enabled = canStep) { gateway.findNext(thread, older = false) }
            IconButton("x", "Close") { gateway.endFind() }
        }
    }
}
