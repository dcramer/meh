package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.collectIsDraggedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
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
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import org.json.JSONArray
import org.json.JSONObject

@Composable
fun OpenAllChoices(
    gateway: Gateway, list: JSONObject?, column: ReadingColumn, thread: String?,
    pick: (JSONObject) -> Unit, back: () -> Unit
) {
    val focus = LocalFocusManager.current
    val moves = tween<IntOffset>(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    var last by remember { mutableStateOf<JSONObject?>(null) }
    if (list != null) SideEffect { last = list }
    LaunchedEffect(list != null) { if (list != null) focus.clearFocus() }
    AnimatedVisibility(list != null, enter = slideInVertically(moves) { it }, exit = slideOutVertically(moves) { it }) {
        (list ?: last)?.let { AllChoices(gateway, it, column, thread, pick, back) }
    }
}

@Composable
private fun AllChoices(
    gateway: Gateway, list: JSONObject, column: ReadingColumn, thread: String?,
    pick: (JSONObject) -> Unit, back: () -> Unit
) {
    val look = LocalLook.current
    val all = list.obj("all") ?: return
    val name = list.str("name")
    val everything = remember(all) { all.rows("rows") }
    val keyboard = LocalFocusManager.current
    var typed by remember { mutableStateOf(gateway.typed.takeIf { gateway.shotOpens != null }.orEmpty()) }
    var found by remember { mutableStateOf<List<JSONObject>?>(null) }
    val rows = if (typed.isBlank()) everything else found ?: everything
    val scroll = rememberLazyListState()
    val isDragged by scroll.interactionSource.collectIsDraggedAsState()
    BackHandler(!LocalUnderThreads.current, back)
    DisposableEffect(keyboard) { onDispose { keyboard.clearFocus() } }
    LaunchedEffect(isDragged) { if (isDragged) keyboard.clearFocus() }
    LaunchedEffect(found) { scroll.scrollToItem(0) }
    LaunchedEffect(typed, everything) {
        found = if (typed.isBlank()) null else try {
            val answer = gateway.request(
                json("ask" to "find_choices", "thread" to thread, "list" to name, "typed" to typed)
            ) as? JSONArray
            answer?.let { its -> List(its.length()) { its.getJSONObject(it) } } ?: found
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            found
        }
    }

    Column(
        Modifier.fillMaxSize().background(look.ink).pointerInput(Unit) { detectTapGestures {} },
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        Box(Modifier.fillMaxWidth().height(Size.bar.grown).padding(horizontal = column.margin), Alignment.CenterStart) {
            Text(all.str("title"), Modifier.semantics { heading() }, style = Type.barTitle, color = look.text)
        }
        Column(
            Modifier.widthIn(max = ReadingColumn.reading + column.margin * 2).fillMaxWidth().weight(1f)
                .padding(bottom = column.bottomGap),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f).padding(horizontal = column.margin - column.padding), scroll
            ) {
                items(rows, { it.str("pick") }) { choice ->
                    ChoiceRow(choice, look.button, column.padding) { pick(choice) }
                }
                if (rows.isEmpty()) item {
                    Box(Modifier.height(Size.row).padding(horizontal = column.padding), Alignment.CenterStart) {
                        Text("No matches.", style = Type.threadTitle, color = look.quiet)
                    }
                }
            }
            Row(
                Modifier.padding(horizontal = column.margin), horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                RoundButton("x", "Back", action = back)
                Search(typed, all.str("search"), Modifier.weight(1f)) { typed = it }
            }
        }
    }
}

@Composable
private fun Search(typed: String, prompt: String, modifier: Modifier, type: (String) -> Unit) {
    val look = LocalLook.current
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    var field by remember { mutableStateOf(TextFieldValue(typed, TextRange(typed.length))) }
    LaunchedEffect(Unit) { if (typed.isNotEmpty()) focus.requestFocus() }
    Row(
        modifier.height(LocalTalkSize.current.height).background(look.composer, CircleShape)
            .outlined(CircleShape).pointerInput(focus, keyboard) {
            detectTapGestures {
                focus.requestFocus()
                keyboard?.show()
            }
        }.padding(horizontal = 18.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon("search", 18.dp)
        BasicTextField(
            field, {
                field = it
                type(it.text)
            },
            Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = prompt },
            singleLine = true,
            textStyle = Type.threadTitle.copy(color = look.text),
            cursorBrush = SolidColor(look.text),
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
            decorationBox = { field ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (typed.isEmpty()) Text(prompt, style = Type.threadTitle, color = look.quiet)
                    field()
                }
            }
        )
    }
}
