package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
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
import androidx.compose.ui.graphics.Color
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
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

private data class ChangedFile(val at: String, val path: String, val counts: Counts?)

@Composable
fun UnfoldingFiles(on: OnPanel, parts: List<JSONObject>, asked: String, unfolds: (List<String>) -> Unit) {
    val look = LocalLook.current
    val at = parts.indexOfFirst { it.str("view") == "unfolds" }
    val node = parts[at]
    val files = remember(node) {
        node.rows("rows").map { ChangedFile(it.str("open"), it.str("title"), it.counts()) }.distinctBy { it.at }
    }
    val find = node.str("find")
    var typed by rememberSaveable { mutableStateOf("") }
    val shown = remember(typed, files) { files.filter { it.path.contains(typed.trim(), ignoreCase = true) } }
    var opened by rememberSaveable(asked) {
        mutableStateOf(listOf(asked.ifEmpty { files.first().at }))
    }
    val seen = shown.map { it.at }.filter { it in opened }
    LaunchedEffect(seen) { unfolds(seen) }
    val lines = remember { mutableStateMapOf<String, List<DiffLine>>() }
    for (one in seen) key(one) {
        val view = on.gateway.look(on.panel, one)?.obj("view")
        LaunchedEffect(view) {
            if (view?.str("view") == "diff") lines[one] = withContext(Dispatchers.Default) { parseDiff(view.str("text")) }
        }
    }
    val isReady = seen.all {
        val its = on.gateway.look(on.panel, it)
        val view = its?.obj("view")
        if (view?.str("view") == "diff") it in lines else view != null || its?.isNull("trouble") == false
    }
    if (isReady) SideEffect { on.gateway.panelReady = true }
    val isFound = asked.isNotEmpty() && files.any { it.at == asked }
    val jump = if (!isFound) 0 else at + files.indexOfFirst { it.at == asked } + if (find.isEmpty()) 0 else 1
    val list = rememberLazyListState(initialFirstVisibleItemIndex = jump)

    LazyColumn(
        Modifier.fillMaxSize(),
        state = list,
        contentPadding = PaddingValues(start = 8.dp, top = 6.dp, end = 8.dp, bottom = 12.dp)
    ) {
        parts.take(at).forEach { part -> item { AroundFiles(on, part) } }
        if (find.isNotEmpty()) item {
            FilterField(find, typed) { typed = it }
            Spacer(Modifier.height(6.dp))
        }
        for (file in shown) {
            val unfolded = file.at in opened
            item(key = file.at) {
                FileHeading(file, unfolded) {
                    opened = if (unfolded) opened - file.at else opened + file.at
                }
            }
            if (unfolded) unfolded(on, file.at, lines[file.at], look.panel)
        }
        parts.drop(at + 1).forEach { part -> item { AroundFiles(on, part) } }
    }
}

@Composable
private fun AroundFiles(on: OnPanel, part: JSONObject) {
    Box(Modifier.padding(horizontal = 8.dp, vertical = 8.dp)) { PanelNode(on, part) }
}

private fun LazyListScope.unfolded(on: OnPanel, at: String, lines: List<DiffLine>?, ground: Color) {
    val its = on.gateway.look(on.panel, at)
    val view = its?.obj("view")
    val trouble = its?.str("trouble").orEmpty()
    item { Spacer(Modifier.fillMaxWidth().height(6.dp).background(ground)) }
    when {
        view?.str("view") == "diff" && lines != null -> diffLines(lines, ground)
        else -> item {
            Box(Modifier.fillMaxWidth().heightIn(min = Size.row).background(ground)) {
                when {
                    view?.str("view") == "diff" -> {}
                    view != null -> Box(Modifier.padding(horizontal = 12.dp)) {
                        PanelNode(OnPanel(on.gateway, on.thread, on.panel, at, its.str("from"), on.again, on.push), view)
                    }
                    trouble.isNotEmpty() -> PanelFailure(trouble, on.again)
                    its?.bool("is_loading") == true -> PanelLoading(Modifier.fillMaxWidth().height(Size.row))
                }
            }
        }
    }
    item {
        val end = RoundedCornerShape(0.dp, 0.dp, Rounded.card, Rounded.card)
        Spacer(Modifier.fillMaxWidth().height(8.dp).background(ground, end))
        Spacer(Modifier.height(4.dp))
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
