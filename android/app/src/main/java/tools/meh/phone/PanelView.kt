package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject

class AroundPanel(
    val isExpanded: Boolean,
    val expand: (() -> Unit)?,
    val back: (() -> Unit)?,
    val close: (() -> Unit)?
)

@Composable
fun PanelPane(
    gateway: Gateway,
    thread: String,
    trail: Trail,
    expand: (() -> Unit)?,
    isModal: Boolean,
    showMessage: () -> Unit
) {
    Box(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
        PanelPages(gateway, thread, trail, expand, showMessage)
        if (isModal) {
            ToastOverlay(
                gateway = gateway,
                alignment = Alignment.TopCenter,
                topInset = Size.bar.grown + 8.dp
            )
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
        pages.removeState(trail.looking?.now?.number ?: page)
        trail.back()
    }

    BackHandler { back() }
    val around = AroundPanel(trail.expanded, expand, if (page == "list") null else ::back, trail::closePanel)
    val (one, looking) = panel.one to trail.looking
    if (looking != null) return LookPage(gateway, trail, looking, pages, around)
    pages.SaveableStateProvider(page) {
        Box(Modifier.fillMaxSize().comesIn()) {
            when {
                one == null && panel.isAll -> AllThingsPage(gateway, thread, trail, around)
                one == null && panel.isSubthreads -> AllSubthreadsPage(gateway, thread, trail, around)
                one == null && panel.isArtifacts -> AllArtifactsPage(gateway, thread, trail, around)
                one == null -> OverviewPage(gateway, thread, trail, around)
                one.has("artifact") -> key(page) {
                    ArtifactPage(gateway, thread, one.str("artifact"), one.str("name"), around)
                }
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
private fun Modifier.comesIn(isThere: Boolean = false): Modifier {
    val isStill = LocalStill.current || isThere
    val shown = remember { Animatable(if (isStill) 1f else 0.2f) }
    LaunchedEffect(Unit) { shown.animateTo(1f, tween(Motion.quick, easing = Motion.curve)) }
    return graphicsLayer { alpha = shown.value }
}

@Composable
private fun LookPage(
    gateway: Gateway, trail: Trail, looking: Looking, pages: SaveableStateHolder, around: AroundPanel
) {
    val open: (String) -> Unit = { id: String ->
        when {
            id != trail.thread -> trail.opensFromPanel(id)
            around.expand == null -> around.close?.invoke()
            else -> trail.expanded = false
        }
    }
    LooksAt(gateway, looking, pages, trail::looks, trail::lists, around.back, open) { shown, _, push ->
        val title = shown?.str("title") ?: trail.panel?.one?.str("name").orEmpty()
        val sum = shown?.obj("sum")
        val subtitle = shown?.str("subtitle").orEmpty().ifEmpty { sum?.str("says").orEmpty() }
        val path = shown?.str("saves").orEmpty()
        val save = { gateway.ask("save_file", "thread" to looking.where.thread, "path" to path) }.takeIf { path.isNotEmpty() }
        PanelHeader(around, title, subtitle, save, sum?.counts())
        val search = shown?.obj("search")
        if (search != null) FindField(search, looking.now.typed, shown.str("first"), push) { words ->
            trail.looks { it.finds(words) }
        }
    }
}

@Composable
fun PageScreen(gateway: Gateway, trail: Trail, showSidebar: (() -> Unit)?) {
    val looking = trail.page ?: return
    val focus = LocalFocusManager.current
    val pages = rememberSaveableStateHolder()
    val back: (() -> Unit)? = if (looking.steps.size == 1) null else {
        {
            focus.clearFocus()
            pages.removeState(looking.now.number)
            trail.looksInPage { it.back() ?: it }
        }
    }
    BackHandler(back != null && !LocalCovered.current) { back?.invoke() }
    BoxWithConstraints(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
        val margin = ReadingColumn.within(maxWidth).margin
        val column = Modifier.widthIn(max = 640.dp).padding(horizontal = margin - ReadingColumn.narrow.margin)
        LooksAt(
            gateway,
            looking,
            pages,
            trail::looksInPage,
            trail::leave,
            back,
            trail::opensFromPage,
            column,
            supportsPullRefresh = true
        ) { shown, on, _ ->
            val name = shown?.str("title").orEmpty()
            val page = gateway.pageFor(looking.currentPlace)
            val fromPage = looking.now.fromPage
            val note = if (fromPage.isNotEmpty()) "From $fromPage" else shown?.str("subtitle").orEmpty()
            val isHtml = shown?.bool("html") == true
            val isNativeLoaded = !isHtml && shown != null && (shown.obj("view") != null || shown.str("trouble").isNotEmpty())
            val isReloading = shown?.bool("is_reloading") == true
            SettingsBar(name, back, note, showSidebar, backToThreads = true) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                    if (isNativeLoaded) {
                        val updatedMs = shown?.takeUnless { it.isNull("updated_ms") }?.optLong("updated_ms", -1L)?.takeIf { it >= 0L }
                        if (updatedMs != null) {
                            UpdatedLabel(updatedMs)
                        }
                        ReloadIconButton(isReloading = isReloading, action = on.reload)
                    }
                    if (page != null) {
                        val pinned = page.bool("pinned")
                        val pageName = page.str("name").ifEmpty { name }
                        val label = "${if (pinned) "Unpin" else "Pin"} $pageName"
                        IconButton(
                            icon = if (pinned) "pinned" else "pin",
                            name = label,
                            isOn = pinned
                        ) {
                            val ext = page.str("extension")
                            val named = page.str("page").ifEmpty { null }
                            gateway.pinPage(ext, named, !pinned)
                        }
                    }
                }
            }
            val picks = shown?.rows("picks").orEmpty()
            if (picks.isNotEmpty()) {
                PickRow(on, picks, column.padding(start = 16.dp, top = 4.dp, end = 16.dp, bottom = 8.dp))
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun LooksAt(
    gateway: Gateway, looking: Looking, pages: SaveableStateHolder, change: ((Looking) -> Looking) -> Unit,
    leave: () -> Unit, back: (() -> Unit)?, open: (String) -> Unit, inside: Modifier = Modifier,
    supportsPullRefresh: Boolean = false, isDialog: Boolean = false,
    above: @Composable ColumnScope.(JSONObject?, OnPanel, (String) -> Unit) -> Unit
) {
    val focus = LocalFocusManager.current
    val (where, step) = looking.currentPlace to looking.now
    val shown = gateway.look(step)
    var question by remember(step.number) { mutableStateOf<Question?>(null) }
    val menu = remember(step.number) { PickMenu() }
    val trackedSteps = remember(looking.id) { mutableStateOf(emptySet<Int>()) }
    LaunchedEffect(looking.steps) {
        val active = looking.steps.mapTo(mutableSetOf()) { it.number }
        for (removed in trackedSteps.value - active) {
            pages.removeState(removed)
        }
        trackedSteps.value = active
    }
    DisposableEffect(looking.id) { onDispose { gateway.looksAway(looking.id) } }
    LaunchedEffect(gateway.old) {
        val old = gateway.old ?: return@LaunchedEffect
        gateway.old = null
        if (old.bool("is_gone")) leave() else change { it.startsOver() }
    }
    val since = shown?.str("since").orEmpty()
    LaunchedEffect(since, where == looking.where) {
        if (since.isNotEmpty() && where == looking.where) change { it.copy(since = since) }
    }
    val goesOnTo = shown?.str("goes_on_to").orEmpty()
    val goesOn = goesOnTo.isNotEmpty() && goesOnTo == step.asked
    LaunchedEffect(goesOn) { if (goesOn) change { it.goesOnTo(goesOnTo) } }
    question?.let { QuestionDialog(gateway, it) { question = null } }
    ConfirmsHtmlAction(gateway)

    pages.SaveableStateProvider(step.number) {
        fun looks(again: Boolean = false, reload: Boolean = false) = gateway.looksAt(looking, again, reload)
        LaunchedEffect(step.at, step.where, step.onScreen, step.asked, step.typed) { looks() }
        DisposableEffect(Unit) {
            gateway.panelReady = false
            onDispose { gateway.panelReady = false }
        }
        fun goes(next: (Looking) -> Looking) =
            change { if (it.now.number == step.number && it.now.at == step.at) next(it) else it }
        val isHtml = shown?.bool("html") == true
        fun push(next: String) {
            focus.clearFocus()
            val ancestor = looking.ancestorIndex(next)
            if (ancestor != null) {
                if (back != null && ancestor == looking.steps.lastIndex - 1) back()
                else goes { it.popTo(ancestor) }
            } else goes {
                it.pushes(next).also { its -> if (isHtml) gateway.stays(step, its.now) }
            }
        }
        fun navigate(raw: String) {
            focus.clearFocus()
            val parsed = parseDestination(raw) ?: return
            val title = shown?.str("title").orEmpty()
            goes { it.pushesDestination(parsed.first, parsed.second, title) }
        }
        val waits = shown != null && (shown.bool("waits") || shown.str("at") != step.at)
        val trouble = shown?.str("trouble").orEmpty()
        val isReloading = shown?.bool("is_reloading") == true
        val on = OnPanel(
            gateway, where, step.at, shown?.str("from").orEmpty(), menu, waits, trouble.isNotEmpty(),
            asks = { question = it },
            again = { looks(again = true) },
            reload = { looks(reload = true) },
            pick = { at -> if (Step.plain(at) == step.at) looks(again = true) else goes { it.picks(Step.plain(at)) } },
            push = ::push,
            navigate = ::navigate,
            open = open
        )
        var pullRefreshing by remember(step.number) { mutableStateOf(false) }
        var sawReloading by remember(step.number) { mutableStateOf(false) }
        LaunchedEffect(pullRefreshing, isReloading) {
            if (!pullRefreshing) {
                sawReloading = false
                return@LaunchedEffect
            }
            if (isReloading) {
                sawReloading = true
            } else if (sawReloading) {
                pullRefreshing = false
                sawReloading = false
            } else {
                delay(1500)
                pullRefreshing = false
            }
        }
        LaunchedEffect(gateway.html.openStep) {
            val openStep = gateway.html.openStep?.takeIf { it.getInt("step") == step.number } ?: return@LaunchedEffect
            gateway.html.openStep = null
            val at = Step.plain(openStep.str("at"))
            if (openStep.bool("replace")) goes { it.picks(at) } else push(at)
        }
        LaunchedEffect(gateway.html.openThread) {
            val thread = gateway.html.openThread ?: return@LaunchedEffect
            gateway.html.openThread = null
            open(thread)
        }
        val wasHtml = remember { isHtml }
        val drawn = remember { arrayOf(step.at) }
        if (shown != null && !waits) drawn[0] = shown.str("at")
        WithPicks(menu, isDialog) {
            Column((if (isDialog) Modifier.fillMaxWidth() else Modifier.fillMaxSize()).comesIn(isThere = wasHtml), horizontalAlignment = Alignment.CenterHorizontally) {
                above(shown, on, ::push)
                val trailSteps = shown?.rows("trail").orEmpty()
                if (trailSteps.isNotEmpty()) {
                    PanelTrailBar(
                        trailSteps,
                        on.waits,
                        ::push,
                        (if (isHtml) Modifier else inside).fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp)
                    )
                }
                val view = shown?.obj("view")
                val opacity by animateFloatAsState(
                    if (shown?.bool("is_old") == true) 0.5f else 1f,
                    tween(if (LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
                )
                val body: @Composable BoxScope.() -> Unit = {
                    when {
                        isHtml -> HtmlPage(gateway, isSeen = !LocalCovered.current && !LocalBehindMenu.current)
                        trouble.isNotEmpty() -> {
                            Column {
                                if (view != null) Box(Modifier.padding(start = 16.dp, top = 16.dp, end = 16.dp)) {
                                    PanelNode(on, view)
                                }
                                PanelFailure(trouble, on.again)
                            }
                            SideEffect { gateway.panelReady = true }
                        }
                        view != null && isDialog -> {
                            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
                                PanelNode(on, view)
                            }
                            SideEffect { gateway.panelReady = true }
                        }
                        view != null -> key(shown.obj("search")?.str("typed"), drawn[0]) {
                            PanelContent(on, view, step) { all -> change { it.unfolds(all) } }
                        }
                        shown?.bool("is_loading") == true ->
                            PanelLoading(if (isDialog) Modifier.fillMaxWidth().height(160.dp) else Modifier.fillMaxSize())
                    }
                }
                val bodyModifier = (if (isHtml) Modifier else inside).fillMaxWidth().weight(1f, fill = !isDialog)
                    .graphicsLayer { alpha = opacity }
                if (supportsPullRefresh && !isHtml) {
                    PullToRefreshBox(
                        isRefreshing = pullRefreshing,
                        onRefresh = {
                            pullRefreshing = true
                            on.reload()
                        },
                        modifier = bodyModifier,
                        content = body
                    )
                } else {
                    Box(bodyModifier, content = body)
                }
                val footer = shown?.obj("footer")
                if (isDialog && footer != null) PanelFooter(on, footer)
            }
        }
    }
}

private fun parseDestination(raw: String): Pair<String, String>? {
    val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return null
    val page = if (obj.isNull("page")) "" else obj.str("page")
    val at = when (val value = obj.opt("at")) {
        null, JSONObject.NULL -> ""
        is String -> JSONObject.quote(value)
        else -> Step.plain(value.toString())
    }
    return page to at
}

@Composable
private fun UpdatedLabel(updatedMs: Long) {
    val look = LocalLook.current
    var nowMs by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(updatedMs) {
        nowMs = System.currentTimeMillis()
        while (true) {
            delay(30_000)
            nowMs = System.currentTimeMillis()
        }
    }
    Text(
        formatUpdated(updatedMs, nowMs),
        style = Type.note,
        color = look.quiet,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier.padding(end = 4.dp)
    )
}

@Composable
private fun ReloadIconButton(isReloading: Boolean, action: () -> Unit) {
    val look = LocalLook.current
    val angle = spinAngle(isReloading, 1050L)
    Box(
        Modifier
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .press(!isReloading, action = action)
            .semantics { contentDescription = "Reload" },
        contentAlignment = Alignment.Center
    ) {
        Icon(
            "rotate-cw",
            Size.iconAlone,
            look.quiet,
            Modifier.graphicsLayer { rotationZ = angle() }
        )
    }
}

private fun formatUpdated(updatedMs: Long, nowMs: Long): String {
    val past = (nowMs - updatedMs).coerceAtLeast(0L)
    return when {
        past < 60_000L -> "Updated just now"
        past < 3_600_000L -> "Updated ${past / 60_000L}m ago"
        past < 86_400_000L -> "Updated ${past / 3_600_000L}h ago"
        else -> "Updated ${past / 86_400_000L}d ago"
    }
}

@Composable
private fun PanelTrailBar(
    steps: List<JSONObject>,
    waits: Boolean,
    push: (String) -> Unit,
    modifier: Modifier = Modifier
) {
    val look = LocalLook.current
    Row(
        modifier.horizontalScroll(rememberScrollState()),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        steps.forEachIndexed { index, step ->
            if (index > 0) {
                Text("/", style = Type.code, color = look.quiet)
            }
            val isLast = index == steps.lastIndex
            val label = step.str("label")
            val open = if (step.isNull("open")) "" else step.str("open")
            if (!isLast && open.isNotEmpty()) {
                Box(Modifier.press(!waits) { push(open) }) {
                    Text(label, style = Type.code, color = look.quiet, maxLines = 1)
                }
            } else {
                Text(label, style = Type.code, color = look.text, maxLines = 1)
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
    around: AroundPanel,
    title: String,
    subtitle: String = "",
    save: (() -> Unit)? = null,
    counts: Counts? = null,
    actions: @Composable RowScope.() -> Unit = {}
) {
    val look = LocalLook.current
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().height(Size.bar.grown).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            if (around.back != null) IconButton("chevron-left", "Back", action = around.back)
            Column(
                Modifier.weight(1f).padding(start = if (around.back == null) 12.dp else 0.dp),
                verticalArrangement = Arrangement.spacedBy(1.dp)
            ) {
                Text(title, Modifier.semantics { heading() }, style = Type.heading, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (subtitle.isNotEmpty()) {
                    Text(subtitle, style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                }
            }
            if (counts != null) Box(Modifier.padding(end = 4.dp)) { LineCounts(counts) }
            if (save != null) IconButton("download", "Save $title", action = save)
            actions()
            around.expand?.let {
                IconButton(
                    if (around.isExpanded) "minimize-2" else "maximize-2",
                    if (around.isExpanded) "Split" else "Expand",
                    action = it
                )
            }
            around.close?.let { IconButton("x", "Close panel", action = it) }
        }
        Spacer(Modifier.fillMaxWidth().height(1.dp).background(look.line))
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
