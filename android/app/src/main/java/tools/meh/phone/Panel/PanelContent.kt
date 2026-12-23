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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.semantics.contentDescription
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
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import org.json.JSONObject

class OnPanel(
    val gateway: Gateway,
    val thread: String,
    val panel: String,
    val at: String,
    val from: String,
    val asks: (Question) -> Unit = {},
    val again: () -> Unit = {},
    val push: (String) -> Unit = {}
) {
    val isBusy get() = gateway.clicking == panel

    fun click(action: String) =
        json("ask" to "click", "thread" to thread, "panel" to panel, "at" to at, "from" to from, "action" to action)

    fun with(at: String, from: String) = OnPanel(gateway, thread, panel, at, from, asks, again, push)
}

class Question(val words: String, val button: String, val field: JSONObject?, val click: JSONObject)

@Composable
fun QuestionDialog(gateway: Gateway, question: Question, close: () -> Unit) {
    val field = question.field
    var typed by remember(question) { mutableStateOf(field?.str("initial").orEmpty()) }
    ConfirmAction(question.words, question.button, close, {
        close()
        gateway.ask(if (field == null) question.click else question.click.put("typed", typed))
    }) {
        if (field != null) ProfileField(field.str("label"), field.str("label"), typed, focused = true) { typed = it }
    }
}

@Composable
fun PanelContent(on: OnPanel, node: JSONObject, looking: Looking? = null, unfolds: (List<String>) -> Unit = {}) {
    val look = LocalLook.current
    val children = remember(node) { node.rows("children") }
    if (looking != null && children.any { it.str("view") == "unfolds" }) {
        return UnfoldingFiles(on, children, looking, unfolds)
    }
    val waits = node.str("view") == "picture" || children.any { it.str("view") == "picture" }
    if (!waits) SideEffect { on.gateway.panelReady = true }
    when (node.str("view")) {
        "picture" -> PanelPicture(on, node)
        "code" -> {
            val lines = remember(node) { node.str("text").lines() }
            val target = node.optInt("line")
            val list = rememberLazyListState()
            LaunchedEffect(target) {
                if (target in 1..lines.size) {
                    list.scrollToItem(target - 1, -list.layoutInfo.viewportSize.height / 2)
                }
            }
            LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = PaddingValues(vertical = 8.dp)) {
                items(lines.size) { index ->
                    CodeLine(index + 1, lines[index], if (target == index + 1) look.raise2 else look.ink)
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
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp)) {
                if (find.isNotEmpty()) item {
                    FilterField(find, typed) { typed = it }
                    Spacer(Modifier.height(12.dp))
                }
                itemsIndexed(rows) { index, row ->
                    val top = if (index == 0) Rounded.popup else 0.dp
                    val bottom = if (index == rows.lastIndex) Rounded.popup else 0.dp
                    Box(Modifier.clip(RoundedCornerShape(top, top, bottom, bottom))) {
                        PanelRow(row, on.push)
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
private fun PanelRow(row: JSONObject, push: (String) -> Unit) {
    val look = LocalLook.current
    val at = row.str("open")
    val press = if (at.isEmpty()) Modifier else Modifier.press { push(at) }
    Box(press) {
        Panel {
            Row(
                Modifier.fillMaxWidth().padding(start = 14.dp * row.optInt("indent").coerceAtLeast(0)),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                val icon = row.str("icon")
                if (icon.isNotEmpty()) {
                    val asset = when (icon) {
                        "folder" -> "folder"
                        "passed" -> "circle-check"
                        "failed" -> "circle-alert"
                        "running" -> "ring"
                        "skipped" -> "circle-dot"
                        "person" -> "meh-face"
                        else -> "file"
                    }
                    val color = when (icon) {
                        "passed" -> look.open
                        "failed" -> look.failed
                        else -> look.quiet
                    }
                    val says = when (icon) {
                        "passed" -> "Passed"
                        "failed" -> "Failed"
                        "running" -> "Running"
                        "skipped" -> "Skipped"
                        else -> null
                    }
                    val said = if (says == null) Modifier else Modifier.semantics { contentDescription = says }
                    Box(said.width(18.dp), contentAlignment = Alignment.Center) {
                        Icon(asset, 15.dp, color)
                    }
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        row.str("title"), style = if (row.bool("mono")) Type.code else Type.sans(Size.control, FontWeight.Medium),
                        color = look.text, maxLines = 1, overflow = TextOverflow.MiddleEllipsis
                    )
                    val detail = row.str("detail")
                    if (detail.isNotEmpty()) {
                        Text(detail, color = look.quiet, style = Type.note, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    val body = row.str("body")
                    if (body.isNotEmpty()) Text(body, color = look.quiet, style = Type.control)
                }
                row.counts()?.let { LineCounts(it) }
                if (at.isNotEmpty()) Icon("chevron-left", 13.dp, modifier = Modifier.rotate(180f))
            }
        }
    }
}

@Composable
fun PanelNode(on: OnPanel, node: JSONObject) {
    val look = LocalLook.current
    val text = node.str("text")
    val label = node.str("label")
    when (node.str("view")) {
        "column" -> Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
            node.rows("children").forEach { PanelNode(on, it) }
        }
        "heading" -> Text(text, Modifier.semantics { heading() }, style = Type.heading, color = look.text)
        "text" -> Text(text, style = Type.reading, color = look.text)
        "quiet" -> Text(text, style = Type.control, color = look.quiet)
        "markdown" -> Text(markdown(on.gateway, text, look), style = Type.reading, color = look.text)
        "rows" -> {
            var typed by rememberSaveable { mutableStateOf("") }
            val find = node.str("find")
            if (find.isNotEmpty()) FilterField(find, typed) { typed = it }
            PanelGroup {
                for (row in node.filtered(typed)) PanelRow(row, on.push)
            }
        }
        "facts" -> PanelGroup {
            val all = node.optJSONArray("rows")
            val code = node.optJSONArray("code")
            val keys = List(code?.length() ?: 0) { code?.optString(it) }
            for (i in 0 until (all?.length() ?: 0)) {
                val pair = all?.optJSONArray(i) ?: continue
                if (pair.length() < 2) continue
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
        "bars" -> PanelGroup {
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
        "meter" -> PanelGroup {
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
        "buttons" -> FlowRow(
            horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            node.rows("buttons").forEach { PanelButton(on, it) }
        }
        "picture", "diff", "code" -> Box(Modifier.fillMaxWidth().heightIn(max = 480.dp)) {
            PanelContent(on, node)
        }
        "nothing" -> Column(
            Modifier.padding(vertical = 24.dp), verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Text(node.str("title"), Modifier.semantics { heading() }, style = Type.heading, color = look.text)
            Text(text, style = Type.control, color = look.quiet)
            node.obj("button")?.let { Box(Modifier.padding(top = 8.dp)) { PanelButton(on, it) } }
        }
        else -> Text("Open this in meh on your computer.", style = Type.control, color = look.quiet)
    }
}

@Composable
fun PanelButton(on: OnPanel, button: JSONObject, isWide: Boolean = false) {
    val look = LocalLook.current
    val link = button.str("link")
    val action = button.str("action")
    if (link.isEmpty() && action.isEmpty()) return
    val label = button.str("label")
    val primary = button.bool("primary")
    val isOn = link.isNotEmpty() || !on.isBusy
    val confirm = button.str("confirm")
    val field = button.obj("ask")
    Box(
        Modifier.alpha(if (isOn) 1f else 0.5f).then(if (isWide) Modifier.fillMaxWidth() else Modifier).height(Size.row)
            .background(if (primary) look.text else look.raise2, RoundedCornerShape(Rounded.control))
            .press(isOn) {
                when {
                    link.isNotEmpty() -> on.gateway.ask("open_link", "url" to link)
                    field != null || confirm.isNotEmpty() ->
                        on.asks(Question(confirm.ifEmpty { label }, label, field, on.click(action)))
                    else -> on.gateway.ask(on.click(action))
                }
            }.padding(horizontal = 14.dp),
        contentAlignment = Alignment.Center
    ) {
        val weight = if (isWide && primary) FontWeight.SemiBold else FontWeight.Normal
        Text(label, color = if (primary) look.ink else look.text, style = Type.sans(Size.control, weight))
    }
}

@Composable
private fun PanelGroup(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.clip(RoundedCornerShape(Rounded.popup)), verticalArrangement = Arrangement.spacedBy(2.dp),
        content = content
    )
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
