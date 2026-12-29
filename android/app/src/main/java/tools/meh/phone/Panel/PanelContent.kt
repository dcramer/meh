package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import org.json.JSONObject

class OnPanel(
    val gateway: Gateway,
    val where: Where,
    val at: String,
    val from: String,
    val menu: PickMenu = PickMenu(),
    val waits: Boolean = false,
    val hasFailed: Boolean = false,
    val asks: (Question) -> Unit = {},
    val again: () -> Unit = {},
    val reload: () -> Unit = {},
    val pick: (String) -> Unit = {},
    val push: (String) -> Unit = {},
    val navigate: (String) -> Unit = {},
    val open: (String) -> Unit = {}
) {
    val thread get() = where.thread
    val isBusy get() = gateway.clicking == where

    fun click(action: String) = where.asks("click", "at" to at, "from" to from, "action" to action)

    fun chooses(line: JSONObject) {
        when {
            !line.isNull("does") -> gateway.ask(click(line.str("does")))
            hasFailed || !line.bool("is_chosen") -> pick(line.str("opens"))
        }
    }

    fun follows(row: JSONObject): (() -> Unit)? {
        val thread = row.str("thread")
        val destination = row.str("destination")
        val at = row.str("open")
        return when {
            thread.isNotEmpty() -> ({ open(thread) })
            destination.isNotEmpty() -> ({ navigate(destination) })
            at.isEmpty() -> null
            row.bool("is_a_pick") -> ({ pick(at) })
            else -> ({ push(at) })
        }
    }

    fun with(at: String, from: String) =
        OnPanel(gateway, where, at, from, menu, false, false, asks, again, reload, pick, push, navigate, open)
}

class Question(
    val words: String,
    val button: String,
    val click: JSONObject,
    val taken: () -> Unit,
    val failed: ((String) -> Unit)? = null
)

@Composable
fun QuestionDialog(gateway: Gateway, question: Question, close: () -> Unit) {
    ConfirmAction(question.words, question.button, close, {
        close()
        gateway.clicks(question.click, question.taken, question.failed)
    }) {}
}

@Composable
fun PanelContent(on: OnPanel, node: JSONObject, step: Step? = null, unfolds: (List<String>) -> Unit = {}) {
    val look = LocalLook.current
    val children = remember(node) { node.rows("children") }
    if (step != null && children.any { it.str("view") == "unfolds" }) {
        return UnfoldingFiles(on, children, step, unfolds)
    }
    val waits = node.str("view") == "picture" || node.str("view") == "file" || children.any { it.str("view") == "picture" }
    if (!waits) SideEffect { on.gateway.panelReady = true }
    when (node.str("view")) {
        "picture" -> PanelPicture(on, node)
        "file" -> PanelFile(on, node)
        "code" -> {
            val lines = remember(node) { node.str("text").lines() }
            val digits = remember(lines) { maxOf(lines.size, 1).toString().length }
            val target = node.optInt("line")
            val list = rememberLazyListState()
            LaunchedEffect(target) {
                if (target in 1..lines.size) {
                    list.scrollToItem(target - 1, -list.layoutInfo.viewportSize.height / 2)
                }
            }
            LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = PaddingValues(vertical = 8.dp)) {
                items(lines.size) { index ->
                    CodeLine(index + 1, lines[index], if (target == index + 1) look.raise2 else look.ink, digits = digits)
                }
            }
        }
        "diff" -> {
            val lines = remember(node) { parseDiff(node.str("text")) }
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(vertical = 8.dp)) {
                diffLines(lines, look.ink)
            }
        }
        "rows" -> {
            var typed by rememberSaveable { mutableStateOf("") }
            val find = node.str("find")
            val rows = remember(node, typed) { node.filtered(typed) }
            val ticks = remember(node) { node.strings("timing_ticks") }
            val hasTiming = node.optDouble("total_ms", 0.0) > 0.0 && rows.any { it.obj("timing") != null }
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp)) {
                if (find.isNotEmpty()) item {
                    FilterField(find, typed) { typed = it }
                    Spacer(Modifier.height(12.dp))
                }
                if (hasTiming && ticks.size == 5 && rows.isNotEmpty()) item {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text(ticks[0], style = Type.code.copy(fontSize = Size.note), color = look.quiet)
                        Text(ticks[2], style = Type.code.copy(fontSize = Size.note), color = look.quiet)
                        Text(ticks[4], style = Type.code.copy(fontSize = Size.note), color = look.quiet)
                    }
                    Spacer(Modifier.height(6.dp))
                }
                itemsIndexed(rows) { index, row ->
                    val top = if (index == 0) Rounded.popup else 0.dp
                    val bottom = if (index == rows.lastIndex) Rounded.popup else 0.dp
                    Box(Modifier.clip(RoundedCornerShape(top, top, bottom, bottom))) {
                        PanelRow(on, row)
                    }
                    Spacer(Modifier.height(2.dp))
                }
            }
        }
        else -> Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp)
        ) {
            PanelNode(on, node)
        }
    }
}

private fun JSONObject.filtered(typed: String): List<JSONObject> {
    val term = typed.trim()
    return rows("rows").filter {
        term.isEmpty() || it.str("title").contains(term, true) || it.str("detail").contains(term, true)
    }
}

@Composable
fun PanelNode(on: OnPanel, node: JSONObject) {
    val look = LocalLook.current
    val text = node.str("text")
    val label = node.str("label")
    when (node.str("view")) {
        "column" -> Column {
            var before: String? = null
            for (child in node.rows("children")) {
                val view = child.str("view")
                before?.let { Spacer(Modifier.height(between(it, view))) }
                PanelNode(on, child)
                before = view
            }
        }
        "heading" -> Text(text, Modifier.semantics { heading() }, style = Type.heading, color = look.text)
        "text" -> Text(text, style = Type.reading, color = look.text)
        "quiet" -> Text(text, style = Type.besideTitle, color = look.quiet)
        "markdown" -> Text(markdown(on.gateway, text, look), style = Type.reading, color = look.text)
        "rows" -> {
            var typed by rememberSaveable { mutableStateOf("") }
            val find = node.str("find")
            val rows = node.filtered(typed)
            val ticks = node.strings("timing_ticks")
            val hasTiming = node.optDouble("total_ms", 0.0) > 0.0 && rows.any { it.obj("timing") != null }
            if (find.isNotEmpty()) {
                FilterField(find, typed) { typed = it }
                Spacer(Modifier.height(10.dp))
            }
            if (hasTiming && ticks.size == 5 && rows.isNotEmpty()) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(ticks[0], style = Type.code.copy(fontSize = Size.note), color = look.quiet)
                    Text(ticks[2], style = Type.code.copy(fontSize = Size.note), color = look.quiet)
                    Text(ticks[4], style = Type.code.copy(fontSize = Size.note), color = look.quiet)
                }
                Spacer(Modifier.height(6.dp))
            }
            SettingsGroup {
                for (row in rows) PanelRow(on, row)
            }
        }
        "pick" -> PanelPick(on, node)
        "shares" -> PanelShares(node)
        "stats" -> PanelStats(node)
        "chart" -> PanelChart(node)
        "table" -> PanelTable(node)
        "facts" -> SettingsGroup {
            val all = node.getJSONArray("rows")
            val keys = node.strings("code")
            for (i in 0 until all.length()) {
                val pair = all.getJSONArray(i)
                Panel {
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        val key = pair.getString(0)
                        Text(key, style = Type.control, color = look.quiet)
                        Spacer(Modifier.weight(1f))
                        Text(
                            pair.getString(1), style = if (key in keys) Type.code else Type.control,
                            color = look.text, maxLines = 1, overflow = TextOverflow.MiddleEllipsis
                        )
                    }
                }
            }
        }
        "bars" -> SettingsGroup {
            Panel {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(label, style = Type.control, color = look.text)
                    val data = node.optJSONArray("values")
                    val values = List(data?.length() ?: 0) { data?.optDouble(it) ?: 0.0 }
                    val most = values.maxOrNull() ?: 0.0
                    if (most > 0) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(3.dp),
                            verticalAlignment = Alignment.Bottom
                        ) {
                            for (value in values) {
                                val height = maxOf(2.0, 48 * value / most).dp
                                Spacer(Modifier.weight(1f).height(height).background(look.bar, RoundedCornerShape(2.dp)))
                            }
                        }
                        Row {
                            Text(node.str("first"), style = Type.note, color = look.quiet)
                            Spacer(Modifier.weight(1f))
                            Text(node.str("last"), style = Type.note, color = look.quiet)
                        }
                    }
                }
            }
        }
        "meter" -> SettingsGroup {
            Panel {
                val percent = node.optDouble("percent", 0.0)
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row {
                        Text(label, Modifier.weight(1f), style = Type.control, color = look.quiet)
                        Text(
                            "${percent.roundToInt()}%", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text
                        )
                    }
                    Box(Modifier.fillMaxWidth().height(6.dp).background(look.raise3, CircleShape)) {
                        val fraction = (percent.toFloat() / 100).coerceIn(0f, 1f)
                        Spacer(Modifier.fillMaxWidth(fraction).fillMaxHeight().background(look.text, CircleShape))
                    }
                }
            }
        }
        "buttons" -> PanelButtons(on, node)
        "picture", "diff", "code" -> Box(Modifier.fillMaxWidth().heightIn(max = 480.dp)) {
            PanelContent(on, node)
        }
        "nothing" -> Column(
            Modifier.padding(vertical = 24.dp), verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Text(node.str("title"), Modifier.semantics { heading() }, style = Type.heading, color = look.text)
            if (text.isNotEmpty()) Text(text, style = Type.control, color = look.quiet)
            node.obj("button")?.let { Box(Modifier.padding(top = 8.dp)) { PanelButton(on, it) } }
        }
        else -> Text("Open this in meh on your computer.", style = Type.control, color = look.quiet)
    }
}

@Composable
private fun PanelFile(on: OnPanel, node: JSONObject) {
    val thread = on.thread ?: return
    val which = node.str("thing")
    val open = { on.gateway.ask("open_thing", "thread" to thread, "thing" to which) }
    DisposableEffect(thread, which) {
        on.gateway.panelReady = false
        open()
        onDispose {
            on.gateway.panelReady = false
            on.gateway.ask("close_thing")
        }
    }
    val thing = on.gateway.thing(thread, which)
    val trouble = thing?.str("trouble").orEmpty()
    Box(Modifier.fillMaxSize()) {
        if (trouble.isEmpty()) PageView(on.gateway, which, node.str("name")) else PanelFailure(trouble, open)
        if (thing?.bool("is_loading") == true) PanelLoading()
    }
}

private fun between(before: String, next: String): Dp = when {
    next == "heading" -> 24.dp
    before == "heading" -> 12.dp
    next == "quiet" -> 10.dp
    else -> 14.dp
}

private val inline = Regex("""\*\*(.+?)\*\*|\*([^*]+)\*|`([^`]+)`|\[([^]]+)]\(([^)]+)\)""")

private fun markdown(gateway: Gateway, text: String, look: Look) = buildAnnotatedString {
    var offset = 0
    for (match in inline.findAll(text)) {
        append(text.substring(offset, match.range.first))
        val groups = match.groupValues
        when {
            groups[1].isNotEmpty() -> withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(groups[1]) }
            groups[2].isNotEmpty() -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(groups[2]) }
            groups[3].isNotEmpty() -> withStyle(SpanStyle(fontFamily = Face.mono)) { append(groups[3]) }
            else -> {
                val styles = TextLinkStyles(SpanStyle(color = look.text, textDecoration = TextDecoration.Underline))
                withLink(LinkAnnotation.Clickable(groups[5], styles) { gateway.ask("open_link", "url" to groups[5]) }) {
                    append(groups[4])
                }
            }
        }
        offset = match.range.last + 1
    }
    append(text.substring(offset))
}
