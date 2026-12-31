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
import androidx.compose.foundation.text.KeyboardActions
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
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

private data class ChangedFile(val at: String, val path: String, val counts: Counts?)

private class Part(val node: JSONObject) {
    val unfolds = node.str("view") == "unfolds"
    val find = node.str("find")
    val files =
        if (unfolds) node.rows("rows").map { ChangedFile(it.str("open"), it.str("title"), it.counts()) } else emptyList()

    fun shown(typed: String) = files.filter { it.path.contains(typed.trim(), ignoreCase = true) }
}

private class ReadDiff(val from: String, val lines: List<DiffLine>)

@Composable
fun UnfoldingFiles(on: OnPanel, children: List<JSONObject>, step: Step, unfolds: (List<String>) -> Unit) {
    val look = LocalLook.current
    val parts = remember(children) { children.map(::Part) }
    val files = remember(parts) { parts.flatMap { it.files } }
    val most = parts.first { it.unfolds }.node.optInt("most")
    val asked = step.asked
    val opened = step.unfolded ?: listOf(asked.ifEmpty { files.first().at })
    val stillThere = remember(files, opened) {
        val all = files.map { it.at }.toSet()
        opened.filter { it in all }
    }
    LaunchedEffect(stillThere, step.unfolded) { if (stillThere != step.unfolded) unfolds(stillThere) }
    var typed by rememberSaveable { mutableStateOf(mapOf<Int, String>()) }
    val read = remember { mutableStateMapOf<String, ReadDiff>() }
    fun lines(at: String) = on.gateway.unfolded(at)?.let { its -> read[at]?.takeIf { it.from == its.str("from") } }?.lines
    for (one in opened) key(one) {
        val its = on.gateway.unfolded(one)
        val view = its?.obj("view")
        LaunchedEffect(view) {
            if (view?.str("view") == "diff") {
                val lines = withContext(Dispatchers.Default) { parseDiff(view.str("text")) }
                read[one] = ReadDiff(its.str("from"), lines)
            } else {
                read.remove(one)
            }
        }
        DisposableEffect(Unit) { onDispose { read.remove(one) } }
    }
    val isReady = opened.all {
        val its = on.gateway.unfolded(it)
        val view = its?.obj("view")
        if (view?.str("view") == "diff") lines(it) != null else view != null || its?.isNull("trouble") == false
    }
    if (isReady) SideEffect { on.gateway.panelReady = true }
    val jump = if (asked.isEmpty()) 0 else maxOf(0, parts.flatMap { part ->
        val find = if (part.find.isEmpty()) emptyList() else listOf("")
        if (part.unfolds) find + part.files.map { it.at } else listOf("")
    }.indexOf(asked))
    val list = rememberLazyListState(initialFirstVisibleItemIndex = jump)

    LazyColumn(
        Modifier.fillMaxSize(),
        state = list,
        contentPadding = PaddingValues(start = 8.dp, top = 6.dp, end = 8.dp, bottom = 12.dp)
    ) {
        parts.forEachIndexed { index, part ->
            if (!part.unfolds) {
                item { AroundFiles(on, part.node) }
                return@forEachIndexed
            }
            val words = typed[index].orEmpty()
            if (part.find.isNotEmpty()) item {
                FilterField(part.find, words) { typed = typed + (index to it) }
                Spacer(Modifier.height(6.dp))
            }
            for (file in part.shown(words)) {
                val unfolded = file.at in opened
                item(key = file.at) {
                    FileHeading(file, unfolded) {
                        unfolds(if (unfolded) opened - file.at else (opened + file.at).takeLast(most))
                    }
                }
                if (unfolded) unfolded(on, file.at, lines(file.at), look.panel)
            }
        }
    }
}

@Composable
private fun AroundFiles(on: OnPanel, part: JSONObject) {
    if (part.str("view") == "buttons") {
        return Box(Modifier.padding(top = 6.dp, bottom = 12.dp)) { PanelButtons(on, part, isWide = true) }
    }
    Box(Modifier.padding(horizontal = 8.dp, vertical = 8.dp)) { PanelNode(on, part) }
}

private fun LazyListScope.unfolded(on: OnPanel, at: String, lines: List<DiffLine>?, ground: Color) {
    val its = on.gateway.unfolded(at)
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
                        PanelNode(on.with(at, its.str("from")), view)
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
            label, Modifier.weight(1f), style = Type.mono(Size.label), color = look.text,
            maxLines = 1, overflow = TextOverflow.StartEllipsis
        )
        file.counts?.let { LineCounts(it) }
    }
}

@Composable
fun FilterField(
    words: String,
    typed: String,
    go: (() -> Unit)? = null,
    hasIcon: Boolean = false,
    type: (String) -> Unit
) {
    val look = LocalLook.current
    BasicTextField(
        typed, type, Modifier.fillMaxWidth().heightIn(min = Size.row.grown)
            .background(look.raise2, RoundedCornerShape(Rounded.control))
            .padding(horizontal = 12.dp, vertical = 8.dp).semantics { contentDescription = words },
        textStyle = Type.control.copy(color = look.text), cursorBrush = SolidColor(look.text),
        keyboardOptions = KeyboardOptions(
            autoCorrectEnabled = false, imeAction = if (go == null) ImeAction.Default else ImeAction.Go
        ),
        keyboardActions = KeyboardActions(onGo = { go?.invoke() }), singleLine = true
    ) { field ->
        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (hasIcon) Icon("search", 15.dp, look.quiet)
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                if (typed.isEmpty()) {
                    Text(words, style = Type.control, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                field()
            }
        }
    }
}
