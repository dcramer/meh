package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun PanelPane(
    gateway: Gateway,
    thread: String,
    trail: Trail,
    panel: JSONObject,
    expand: (() -> Unit)?,
    coversThread: Boolean,
    showMessage: () -> Unit,
    close: () -> Unit
) {
    Column(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
        Box(Modifier.weight(1f)) { PanelPages(gateway, thread, trail, panel, expand, showMessage, close) }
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
    trail: Trail,
    panel: JSONObject,
    expand: (() -> Unit)?,
    showMessage: () -> Unit,
    close: () -> Unit
) {
    val expanded = trail.expanded
    val ref = panel.obj("screen") ?: panel.obj("at")
    if (panel.str("panel") == "screen" && ref != null) {
        key(thread, ref.str("by"), ref.str("id")) {
            LivePane(gateway, thread, ref, expanded, expand, showMessage, close)
        }
        return
    }

    if (!panel.isNull("picture") || !panel.isNull("view")) {
        key(panel) { AttachmentPage(gateway, thread, panel, expanded, expand, close) }
        return
    }
    trail.looking?.let { LookPages(gateway, thread, it, trail::looks, expanded, expand, close) }
}

@Composable
private fun AttachmentPage(
    gateway: Gateway, thread: String, panel: JSONObject, expanded: Boolean, expand: (() -> Unit)?, close: () -> Unit
) {
    DisposableEffect(Unit) {
        gateway.panelReady = false
        onDispose { gateway.panelReady = false }
    }
    Column(Modifier.fillMaxSize()) {
        PanelHeader(panel.str("title"), "", expanded, expand, close)
        val view = panel.obj("view")
        if (view == null) {
            PanelImage(gateway, panel, panel.str("title"))
        } else {
            PanelContent(OnPanel(gateway, thread, panel.str("panel"), "", ""), view)
        }
    }
}

@Composable
private fun LookPages(
    gateway: Gateway, thread: String, looking: Looking, turns: ((Looking) -> Looking) -> Unit,
    expanded: Boolean, expand: (() -> Unit)?, close: () -> Unit
) {
    val focus = LocalFocusManager.current
    val pages = rememberSaveableStateHolder()
    val (tab, at, stack) = Triple(looking.panel, looking.at, looking.stack)
    val unfoldsAt = looking.unfoldsAt
    val page = "$tab/${stack.size}/$at/$unfoldsAt"
    var question by remember(page) { mutableStateOf<Question?>(null) }
    val shown = gateway.look(tab, at)
    val up = shown?.str("up").orEmpty()

    fun back() {
        focus.clearFocus()
        pages.removeState(page)
        turns { it.back(up) }
    }

    BackHandler(stack.isNotEmpty() || up.isNotEmpty()) { back() }
    DisposableEffect(thread) { onDispose { gateway.looksAway() } }
    LaunchedEffect(gateway.gonePanel) { if (gateway.gonePanel == tab) close() }
    val hasArrived = looking.isLinked && shown?.obj("view") != null
    LaunchedEffect(hasArrived) { if (hasArrived) turns { it.arrives(up) } }
    val goesOnTo = shown?.str("goes_on_to").orEmpty()
    val goesOn = goesOnTo.isNotEmpty() && goesOnTo == unfoldsAt
    LaunchedEffect(goesOn) { if (goesOn) turns { it.goesOnTo(goesOnTo) } }
    question?.let { QuestionDialog(gateway, it) { question = null } }

    pages.SaveableStateProvider(page) {
        fun looks(again: Boolean = false) = gateway.looksAt(thread, looking, again)
        LaunchedEffect(thread, looking.onScreen, unfoldsAt) { looks() }
        DisposableEffect(Unit) {
            gateway.panelReady = false
            onDispose { gateway.panelReady = false }
        }
        Column(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
            val title = shown?.str("title").orEmpty()
            val path = shown?.str("saves").orEmpty()
            val save = { gateway.ask("save_file", "thread" to thread, "path" to path) }.takeIf { path.isNotEmpty() }
            val panels = gateway.panels.rows("all").map { it.str("id") to it.str("name") }
            if (stack.isEmpty() && up.isEmpty() && panels.size > 1) {
                PanelBar(expanded, expand, close) {
                    Segments(panels, tab) {
                        if (it != tab) {
                            focus.clearFocus()
                            turns { _ -> Looking(it) }
                        }
                    }
                    Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                        shown?.obj("sum")?.let { ChangeSummary(it) }
                    }
                    if (save != null) IconButton("download", "Save $title", action = save)
                }
            } else {
                PanelHeader(
                    title, shown?.str("subtitle").orEmpty(), expanded, expand, close,
                    if (stack.isEmpty() && up.isEmpty()) null else ::back, save
                )
            }
            val view = shown?.obj("view")
            val trouble = shown?.str("trouble").orEmpty()
            when {
                view != null -> {
                    val on = OnPanel(
                        gateway, thread, tab, at, shown.str("from"), { question = it }, { looks(again = true) }
                    ) { next ->
                        focus.clearFocus()
                        if (next == up) back() else turns { it.pushes(next) }
                    }
                    PanelContent(on, view, looking) { turns { its -> its.unfolds(it) } }
                }
                trouble.isNotEmpty() -> {
                    PanelFailure(trouble) { looks(again = true) }
                    SideEffect { gateway.panelReady = true }
                }
                shown?.bool("is_loading") == true -> PanelLoading()
            }
        }
    }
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
            Text(title, Modifier.semantics { heading() }, style = Type.heading, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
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
private fun ChangeSummary(sum: JSONObject) {
    val files = sum.str("says")
    val counts = sum.counts() ?: return
    val style = Type.mono(Size.note)
    val measurer = rememberTextMeasurer()
    val says = "$files, ${counts.added} added, ${counts.removed} removed"
    BoxWithConstraints(Modifier.padding(end = 6.dp).clearAndSetSemantics { contentDescription = says }) {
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
