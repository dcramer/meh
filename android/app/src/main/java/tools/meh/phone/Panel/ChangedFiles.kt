package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

private data class ChangedFile(val path: String, val counts: Counts?)

private sealed interface DiffState {
    data object Loading : DiffState
    data class Failed(val why: String) : DiffState
    data class Loaded(val lines: List<DiffLine>) : DiffState
}

@Composable
fun ChangedFiles(gateway: Gateway, thread: String, node: JSONObject, asked: String?) {
    val look = LocalLook.current
    val files = remember(node, asked) {
        val all = node.rows("rows").map { ChangedFile(it.str("title"), it.counts()) }
        if (asked == null || all.any { it.path == asked }) all else listOf(ChangedFile(asked, null)) + all
    }
    val find = node.str("find")
    val first = asked ?: files.firstOrNull()?.path
    var typed by rememberSaveable { mutableStateOf("") }
    val shown = remember(typed, files) { files.filter { it.path.contains(typed.trim(), ignoreCase = true) } }
    var opened by rememberSaveable { mutableStateOf(listOfNotNull(first)) }
    val seen = remember { mutableStateMapOf<String, DiffState>() }
    val scope = rememberCoroutineScope()
    val jump = if (asked == null) 0 else files.indexOfFirst { it.path == asked } + if (find.isEmpty()) 0 else 1
    val list = rememberLazyListState(initialFirstVisibleItemIndex = jump)

    fun load(path: String) {
        if (seen[path] is DiffState.Loaded || seen[path] is DiffState.Loading) return
        seen[path] = DiffState.Loading
        scope.launch {
            seen[path] = try {
                val result = gateway.loadPanel(thread, "changes", json("change" to path))
                val text = result.getJSONObject("view").str("text")
                DiffState.Loaded(withContext(Dispatchers.Default) { parseDiff(text) })
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                DiffState.Failed(error.message ?: "Couldn't open $path.")
            }
        }
    }

    LaunchedEffect(Unit) { opened.forEach(::load) }
    if (opened.all { seen[it] != null && seen[it] !is DiffState.Loading }) {
        SideEffect { gateway.panelReady = true }
    }

    LazyColumn(
        Modifier.fillMaxSize(),
        state = list,
        contentPadding = PaddingValues(start = 8.dp, top = 6.dp, end = 8.dp, bottom = 12.dp)
    ) {
        if (find.isNotEmpty()) item {
            FilterField(find, typed) { typed = it }
            Spacer(Modifier.height(6.dp))
        }
        for (file in shown) {
            val path = file.path
            val unfolded = path in opened
            item(key = path) {
                FileHeading(file, unfolded) {
                    if (unfolded) {
                        opened = opened - path
                    } else {
                        opened = opened + path
                        load(path)
                    }
                }
            }
            if (unfolded) {
                item { Spacer(Modifier.fillMaxWidth().height(6.dp).background(look.panel)) }
                when (val result = seen[path]) {
                    null, DiffState.Loading -> item {
                        PanelLoading(Modifier.fillMaxWidth().height(Size.row).background(look.panel))
                    }
                    is DiffState.Failed -> item {
                        Box(Modifier.fillMaxWidth().background(look.panel)) {
                            PanelFailure(result.why) { load(path) }
                        }
                    }
                    is DiffState.Loaded -> diffLines(result.lines, look.panel)
                }
                item {
                    val end = RoundedCornerShape(0.dp, 0.dp, Rounded.card, Rounded.card)
                    Spacer(Modifier.fillMaxWidth().height(8.dp).background(look.panel, end))
                    Spacer(Modifier.height(4.dp))
                }
            }
        }
    }
}

@Composable
private fun FileHeading(file: ChangedFile, unfolded: Boolean, toggle: () -> Unit) {
    val look = LocalLook.current
    val bottom = if (unfolded) 0.dp else Rounded.card
    val shape = RoundedCornerShape(Rounded.card, Rounded.card, bottom, bottom)
    val angle by animateFloatAsState(
        if (unfolded) 0f else -90f,
        tween(if (LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
    )
    Row(
        Modifier.fillMaxWidth().padding(bottom = if (unfolded) 0.dp else 4.dp).heightIn(min = Size.row)
            .background(look.raise, shape).press(action = toggle).padding(horizontal = 12.dp)
            .semantics {
                heading()
                stateDescription = if (unfolded) "Unfolded" else "Folded"
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp)
    ) {
        Icon("chevron-down", 13.dp, modifier = Modifier.rotate(angle))
        val label = buildAnnotatedString {
            append(file.path)
            addStyle(SpanStyle(color = look.quiet), 0, file.path.lastIndexOf('/') + 1)
        }
        Text(
            label, Modifier.weight(1f), style = Type.mono(13.sp), color = look.text,
            maxLines = 1, overflow = TextOverflow.StartEllipsis
        )
        file.counts?.let { LineCounts(it) }
    }
}

@Composable
fun FilterField(words: String, typed: String, type: (String) -> Unit) {
    val look = LocalLook.current
    BasicTextField(
        typed, type, Modifier.fillMaxWidth().height(Size.row)
            .background(look.raise2, RoundedCornerShape(Rounded.control))
            .padding(horizontal = 12.dp).semantics { contentDescription = words },
        textStyle = Type.control.copy(color = look.text), cursorBrush = SolidColor(look.text),
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false), singleLine = true
    ) { field ->
        Box(contentAlignment = Alignment.CenterStart) {
            if (typed.isEmpty()) Text(words, style = Type.control, color = look.quiet)
            field()
        }
    }
}
