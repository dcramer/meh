package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

@Composable
fun WordsScreen(gateway: Gateway, back: () -> Unit) {
    val look = LocalLook.current
    val words = gateway.state.rows("words")
    val canEdit = gateway.manages
    val scope = rememberCoroutineScope()
    var typed by rememberSaveable { mutableStateOf("") }
    var trouble by remember { mutableStateOf<String?>(null) }
    var heardTrouble by remember { mutableStateOf<Pair<String, String>?>(null) }
    var replacing by remember { mutableStateOf<String?>(null) }

    DisposableEffect(Unit) {
        gateway.trouble = null
        onDispose { gateway.trouble = null }
    }

    fun addWord() {
        val word = typed.trim()
        if (word.isEmpty()) return
        trouble = null
        heardTrouble = null
        gateway.trouble = null
        scope.launch {
            try {
                gateway.request(json("ask" to "set_word", "word" to word, "on" to true))
                if (typed.trim() == word) typed = ""
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                trouble = error.message
            }
        }
    }

    fun removeWord(word: String) {
        trouble = null
        heardTrouble = null
        gateway.trouble = null
        gateway.ask("set_word", "word" to word, "on" to false)
    }

    fun addHeard(word: String, heard: String) {
        val trimmed = heard.trim()
        if (trimmed.isEmpty()) return
        trouble = null
        heardTrouble = null
        gateway.trouble = null
        scope.launch {
            try {
                gateway.request(json("ask" to "set_heard_as", "word" to word, "heard" to trimmed, "on" to true))
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                heardTrouble = word to error.message.orEmpty()
            }
        }
    }

    fun removeHeard(word: String, heard: String) {
        trouble = null
        heardTrouble = null
        gateway.trouble = null
        gateway.ask("set_heard_as", "word" to word, "heard" to heard, "on" to false)
    }

    SettingsPage("Names and words", back, spacing = 16.dp) {
        Text(
            "Speech to text writes these when it hears something like them, on all your devices.",
            style = Type.besideTitle, color = look.quiet
        )
        gateway.trouble?.let { FailedLine(it) }
        if (canEdit || words.isNotEmpty()) {
            SettingsGroup {
                if (canEdit) {
                    AddWordRow(typed, trouble, {
                        typed = it
                        trouble = null
                    }, ::addWord)
                }
                for (item in words) {
                    val word = item.str("word")
                    WordRow(
                        word = word,
                        heardAs = item.strings("heard_as"),
                        canEdit = canEdit,
                        trouble = heardTrouble?.takeIf { it.first == word }?.second,
                        onAddHeard = {
                            heardTrouble = null
                            replacing = word
                        },
                        onRemoveWord = { removeWord(word) },
                        onRemoveHeard = { removeHeard(word, it) }
                    )
                }
            }
        } else {
            Text("Add words in the desktop app.", style = Type.control, color = look.quiet)
        }
    }

    replacing?.let { word ->
        NameDialog(
            title = "What does it write instead of $word?",
            action = "Replace",
            label = "Wrong word",
            initial = "",
            close = { replacing = null },
            change = { addHeard(word, it) }
        )
    }
}

@Composable
private fun AddWordRow(typed: String, trouble: String?, onChange: (String) -> Unit, onAdd: () -> Unit) {
    val look = LocalLook.current
    Panel {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                BasicTextField(
                    typed, onChange,
                    Modifier.weight(1f).heightIn(min = Size.row)
                        .background(look.raise2, RoundedCornerShape(Rounded.control))
                        .padding(horizontal = 12.dp, vertical = 10.dp)
                        .semantics { contentDescription = "A name or word you use" },
                    textStyle = Type.control.copy(color = look.text),
                    cursorBrush = SolidColor(look.text),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { onAdd() }),
                    singleLine = true,
                    decorationBox = { field ->
                        Box(contentAlignment = Alignment.CenterStart) {
                            if (typed.isEmpty()) Text("A name or word you use", style = Type.control, color = look.quiet)
                            field()
                        }
                    }
                )
                PlainButton("Add", action = onAdd)
            }
            trouble?.takeIf { it.isNotEmpty() }?.let { FailedLine(it) }
        }
    }
}

@Composable
private fun WordRow(
    word: String,
    heardAs: List<String>,
    canEdit: Boolean,
    trouble: String?,
    onAddHeard: () -> Unit,
    onRemoveWord: () -> Unit,
    onRemoveHeard: (String) -> Unit
) {
    val look = LocalLook.current
    Panel {
        Column(verticalArrangement = Arrangement.spacedBy(0.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(word, Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                if (canEdit) {
                    Box(Modifier.offset(x = (Size.row - Size.iconAlone) / 2)) {
                        IconButton("x", "Remove $word", action = onRemoveWord)
                    }
                }
            }
            if (canEdit || heardAs.isNotEmpty()) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Box(Modifier.heightIn(min = Size.row).padding(end = 2.dp), Alignment.CenterStart) {
                        Text("Replaces", style = Type.note, color = look.quiet)
                    }
                    for (wrong in heardAs) {
                        if (canEdit) {
                            Box(
                                Modifier.defaultMinSize(minWidth = Size.row, minHeight = Size.row)
                                    .press { onRemoveHeard(wrong) }
                                    .clearAndSetSemantics { contentDescription = "Stop replacing $wrong with $word" },
                                contentAlignment = Alignment.Center
                            ) {
                                Row(
                                    Modifier.background(look.raise2, RoundedCornerShape(Rounded.control))
                                        .padding(horizontal = 9.dp, vertical = 5.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                                ) {
                                    Text(wrong, style = Type.note, color = look.text)
                                    Icon("x", 11.dp, look.quiet)
                                }
                            }
                        } else {
                            Box(Modifier.heightIn(min = Size.row), Alignment.Center) {
                                Text(
                                    wrong,
                                    Modifier.background(look.raise2, RoundedCornerShape(Rounded.control))
                                        .padding(horizontal = 9.dp, vertical = 5.dp),
                                    style = Type.note, color = look.text
                                )
                            }
                        }
                    }
                    if (canEdit) {
                        Box(
                            Modifier.defaultMinSize(minWidth = Size.row, minHeight = Size.row)
                                .press(action = onAddHeard)
                                .semantics { contentDescription = "Replace something with $word" },
                            contentAlignment = Alignment.Center
                        ) {
                            Box(
                                Modifier.background(look.raise2, RoundedCornerShape(Rounded.control))
                                    .padding(horizontal = 9.dp, vertical = 6.dp),
                                contentAlignment = Alignment.Center
                            ) {
                                Icon("plus", 13.dp, look.quiet)
                            }
                        }
                    }
                }
            }
            trouble?.takeIf { it.isNotEmpty() }?.let {
                Box(Modifier.padding(top = 4.dp)) { FailedLine(it) }
            }
        }
    }
}
