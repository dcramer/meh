package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

class AroundPanel(
    val isExpanded: Boolean,
    val expand: (() -> Unit)?,
    val back: (() -> Unit)?,
    val close: () -> Unit
)

@Composable
fun PanelPane(
    gateway: Gateway,
    thread: String,
    trail: Trail,
    expand: (() -> Unit)?,
    coversThread: Boolean,
    showMessage: () -> Unit
) {
    Column(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
        Box(Modifier.weight(1f)) { PanelPages(gateway, thread, trail, expand, showMessage) }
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
    expand: (() -> Unit)?,
    showMessage: () -> Unit
) {
    val panel = trail.panel ?: return
    val focus = LocalFocusManager.current
    val pages = rememberSaveableStateHolder()
    val page = trail.panelPage

    fun back() {
        focus.clearFocus()
        pages.removeState(page)
        trail.back()
    }

    BackHandler { back() }
    val around = AroundPanel(trail.expanded, expand, if (page == "list") null else ::back, trail::closePanel)
    val (one, looking) = panel.one to trail.looking
    if (looking != null) return LookPage(gateway, thread, trail, looking, page, pages, around)
    pages.SaveableStateProvider(page) {
        Box(Modifier.fillMaxSize().comesIn()) {
            when {
                one == null && panel.isAll -> AllThingsPage(gateway, thread, trail, around)
                one == null -> OverviewPage(gateway, thread, trail, around)
                one.has("thing") -> key(page) { ThingPage(gateway, thread, one, around) }
                else -> {
                    val screen = one.obj("screen") ?: one.obj("at") ?: return@Box
                    key(page) { LivePane(gateway, thread, screen, around, showMessage) }
                }
            }
        }
    }
}

@Composable
private fun Modifier.comesIn(): Modifier {
    val isStill = LocalStill.current
    val shown = remember { Animatable(if (isStill) 1f else 0.2f) }
    LaunchedEffect(Unit) { shown.animateTo(1f, tween(Motion.quick, easing = Motion.curve)) }
    return graphicsLayer { alpha = shown.value }
}

@Composable
private fun LookPage(
    gateway: Gateway, thread: String, trail: Trail, looking: Looking, page: String, pages: SaveableStateHolder,
    around: AroundPanel
) {
    val focus = LocalFocusManager.current
    val (panel, at) = looking.panel to looking.at
    val unfoldsAt = looking.unfoldsAt
    var question by remember(page) { mutableStateOf<Question?>(null) }
    val shown = gateway.look(panel, at)
    DisposableEffect(thread) { onDispose { gateway.looksAway() } }
    LaunchedEffect(gateway.gonePanel) { if (gateway.gonePanel == panel) trail.lists() }
    val goesOnTo = shown?.str("goes_on_to").orEmpty()
    val goesOn = goesOnTo.isNotEmpty() && goesOnTo == unfoldsAt
    LaunchedEffect(goesOn) { if (goesOn) trail.looks { it.goesOnTo(goesOnTo) } }
    question?.let { QuestionDialog(gateway, it) { question = null } }

    pages.SaveableStateProvider(page) {
        fun looks(again: Boolean = false) = gateway.looksAt(thread, looking, again)
        LaunchedEffect(thread, looking.onScreen, unfoldsAt, looking.typedAt) { looks() }
        DisposableEffect(Unit) {
            gateway.panelReady = false
            onDispose { gateway.panelReady = false }
        }
        Column(Modifier.fillMaxSize().comesIn()) {
            val title = shown?.str("title") ?: trail.panel?.one?.str("name").orEmpty()
            val sum = shown?.obj("sum")
            val subtitle = shown?.str("subtitle").orEmpty().ifEmpty { sum?.str("says").orEmpty() }
            val path = shown?.str("saves").orEmpty()
            val save = { gateway.ask("save_file", "thread" to thread, "path" to path) }.takeIf { path.isNotEmpty() }
            PanelHeader(around, title, subtitle, save, sum?.counts())
            fun push(next: String) {
                focus.clearFocus()
                if (looking.isBehind(next)) around.back?.invoke() else trail.looks { it.pushes(next) }
            }
            val search = shown?.obj("search")
            if (search != null) FindField(search, looking.typedAt, shown?.str("first").orEmpty(), ::push) { words ->
                trail.looks { it.finds(words) }
            }
            val view = shown?.obj("view")
            val trouble = shown?.str("trouble").orEmpty()
            when {
                view != null -> {
                    val on = OnPanel(
                        gateway, thread, panel, at, shown.str("from"), { question = it }, { looks(again = true) }, ::push
                    )
                    key(search?.str("typed")) {
                        PanelContent(on, view, looking) { trail.looks { its -> its.unfolds(it) } }
                    }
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
private fun FindField(
    search: JSONObject, typed: String, first: String, open: (String) -> Unit, type: (String) -> Unit
) {
    var opensFirst by remember { mutableStateOf(false) }
    val hasCome = typed.isNotBlank() && search.str("typed") == typed
    LaunchedEffect(opensFirst, hasCome, first) {
        if (!opensFirst || !hasCome) return@LaunchedEffect
        opensFirst = false
        if (first.isNotEmpty()) open(first)
    }
    Box(Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp)) {
        FilterField(search.str("label"), typed, go = { opensFirst = typed.isNotBlank() }) {
            opensFirst = false
            type(it)
        }
    }
}

@Composable
fun PanelHeader(
    around: AroundPanel, title: String, subtitle: String = "", save: (() -> Unit)? = null, counts: Counts? = null
) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().height(Size.bar).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        if (around.back != null) IconButton("chevron-left", "Back", action = around.back)
        Column(
            Modifier.weight(1f).padding(start = if (around.back == null) 8.dp else 0.dp),
            verticalArrangement = Arrangement.spacedBy(1.dp)
        ) {
            Text(title, Modifier.semantics { heading() }, style = Type.heading, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (subtitle.isNotEmpty()) {
                Text(subtitle, style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            }
        }
        if (counts != null) Box(Modifier.padding(end = 4.dp)) { LineCounts(counts) }
        if (save != null) IconButton("download", "Save $title", action = save)
        around.expand?.let { PlainButton(if (around.isExpanded) "Split" else "Expand", action = it) }
        IconButton("x", "Close panel", action = around.close)
    }
    Spacer(Modifier.fillMaxWidth().height(1.dp).background(look.line))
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
