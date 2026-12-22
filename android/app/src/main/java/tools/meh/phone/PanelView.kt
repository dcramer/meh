package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun PanelPane(
    gateway: Gateway,
    thread: String,
    panel: JSONObject,
    expanded: Boolean,
    expand: (() -> Unit)?,
    coversThread: Boolean,
    showMessage: () -> Unit,
    close: () -> Unit
) {
    Column(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
        Box(Modifier.weight(1f)) { PanelPages(gateway, thread, panel, expanded, expand, showMessage, close) }
        if (coversThread) BoxWithConstraints(Modifier.fillMaxWidth()) {
            val column = ReadingColumn.within(maxWidth)
            Column(Modifier.padding(bottom = 6.dp)) { ThreadNews(gateway, column) }
        }
    }
}

@Composable
private fun PanelPages(
    gateway: Gateway,
    thread: String,
    panel: JSONObject,
    expanded: Boolean,
    expand: (() -> Unit)?,
    showMessage: () -> Unit,
    close: () -> Unit
) {
    val initial = panel.str("panel")
    val at = panel.obj("at")
    val ref = panel.obj("screen") ?: at
    if (initial == "screen" && ref != null) {
        key(thread, ref.str("by"), ref.str("id")) {
            LivePane(gateway, thread, ref, expanded, expand, showMessage, close)
        }
        return
    }

    val focus = LocalFocusManager.current
    val inline = !panel.isNull("image") || !panel.isNull("view")
    val change = at?.str("change")?.takeIf { it.isNotEmpty() }
    var tab by rememberSaveable(panel) { mutableStateOf(initial) }
    var stack by rememberSaveable(panel) {
        val push = at != null && change == null && !inline
        mutableStateOf(if (push) listOf(at.toString()) else emptyList())
    }
    val pages = rememberSaveableStateHolder()
    val page = "${tab}/${stack.size}"
    fun back() {
        focus.clearFocus()
        pages.removeState(page)
        stack = stack.dropLast(1)
    }
    BackHandler(stack.isNotEmpty()) { back() }

    pages.SaveableStateProvider(page) {
        val pushed = stack.isNotEmpty()
        val location = stack.lastOrNull()
        var answer by remember(panel) { mutableStateOf(if (inline) panel else null) }
        var trouble by remember(panel) { mutableStateOf<String?>(null) }
        var retries by remember { mutableIntStateOf(0) }
        DisposableEffect(panel) {
            gateway.panelReady = false
            onDispose { gateway.panelReady = false }
        }
        LaunchedEffect(panel, retries) {
            if (!inline) {
                trouble = null
                try {
                    answer = gateway.loadPanel(thread, tab, location?.let { JSONObject(it) })
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    trouble = error.message ?: "Couldn't open that."
                }
            }
        }
        val content = answer?.obj("view")
        val title = answer?.str("title").orEmpty().ifEmpty { tab.replaceFirstChar { it.titlecase() } }
        val subtitle = answer?.str("subtitle").orEmpty()
        val changes = tab == "changes" && content?.str("view") == "rows"
        Column(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
            if (!pushed && !inline && (tab == "changes" || tab == "files")) {
                PanelBar(expanded, expand, close) {
                    Segments(listOf("changes" to "Changes", "files" to "Files"), tab) {
                        focus.clearFocus()
                        tab = it
                    }
                    Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                        if (changes) ChangeSummary(content, subtitle)
                    }
                }
            } else {
                val path = answer?.str("saves").orEmpty().takeIf { it.isNotEmpty() && trouble == null }
                val save = path?.let { { gateway.ask("save_file", "thread" to thread, "path" to it) } }
                PanelHeader(title, subtitle, expanded, expand, close, if (pushed) ::back else null, save)
            }
            when {
                trouble != null -> {
                    PanelFailure(trouble.orEmpty()) { retries++ }
                    SideEffect { gateway.panelReady = true }
                }
                answer?.isNull("image") == false -> PanelImage(gateway, checkNotNull(answer))
                content == null -> PanelLoading()
                changes -> ChangedFiles(gateway, thread, content, change)
                else -> {
                    PanelContent(gateway, content) { next ->
                        focus.clearFocus()
                        gateway.scope.launch {
                            if (tab != "files" || gateway.showsFile(thread, next)) stack = stack + next.toString()
                        }
                    }
                    SideEffect { gateway.panelReady = true }
                }
            }
        }
    }
}

suspend fun Gateway.loadPanel(thread: String, tab: String, at: JSONObject? = null): JSONObject {
    val ask = json("ask" to "panel", "thread" to thread, "panel" to tab)
    if (at != null) ask.put("at", at)
    return request(ask) as JSONObject
}

private suspend fun Gateway.showsFile(thread: String, at: JSONObject): Boolean = try {
    val opened = request(json("ask" to "open_file", "thread" to thread, "at" to at)) as JSONObject
    opened.bool("shows")
} catch (error: CancellationException) {
    throw error
} catch (error: Exception) {
    trouble = error.message
    false
}

@Composable
fun PanelHeader(
    title: String,
    subtitle: String,
    expanded: Boolean,
    expand: (() -> Unit)?,
    close: () -> Unit,
    back: (() -> Unit)? = null,
    save: (() -> Unit)? = null
) {
    val look = LocalLook.current
    PanelBar(expanded, expand, close) {
        if (back != null) IconButton("chevron-left", "Back", action = back)
        Column(
            Modifier.weight(1f).padding(start = if (back == null) 8.dp else 0.dp),
            verticalArrangement = Arrangement.spacedBy(1.dp)
        ) {
            Text(title, style = Type.heading, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (subtitle.isNotEmpty()) {
                Text(subtitle, style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            }
        }
        if (save != null) IconButton("download", "Save $title", action = save)
    }
}

@Composable
private fun PanelBar(
    expanded: Boolean,
    expand: (() -> Unit)?,
    close: () -> Unit,
    leading: @Composable RowScope.() -> Unit
) {
    Row(
        Modifier.fillMaxWidth().height(Size.bar).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        leading()
        if (expand != null) PlainButton(if (expanded) "Split" else "Expand") { expand() }
        IconButton("x", "Close panel", action = close)
    }
    Spacer(Modifier.fillMaxWidth().height(1.dp).background(LocalLook.current.line))
}

@Composable
private fun ChangeSummary(node: JSONObject, files: String) {
    val counts = remember(node) {
        node.rows("rows").mapNotNull { it.counts() }.fold(Counts(0, 0)) { total, next -> total + next }
    }
    val style = Type.mono(Size.note)
    val measurer = rememberTextMeasurer()
    BoxWithConstraints(Modifier.padding(end = 6.dp)) {
        val textWidth = measurer.measure(files, style).size.width
        val signs = measurer.measure("+${counts.added}−${counts.removed}", style).size.width
        val pair = signs + with(LocalDensity.current) { 6.dp.roundToPx() }
        val available = constraints.maxWidth - pair - with(LocalDensity.current) { 8.dp.roundToPx() }
        if (constraints.maxWidth >= pair) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (available >= textWidth) {
                    Text(files, style = style, color = LocalLook.current.text)
                }
                LineCounts(counts)
            }
        }
    }
}

@Composable
fun PanelLoading(modifier: Modifier = Modifier.fillMaxSize()) {
    Box(modifier, contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.size(22.dp), LocalLook.current.quiet, 2.dp, trackColor = Color.Transparent)
    }
}

@Composable
fun PanelFailure(words: String, retry: () -> Unit) {
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        FailedLine(words)
        PlainButton("Try again") { retry() }
    }
}
