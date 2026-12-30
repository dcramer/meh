package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private val gap = 8.dp
private val cardWidth = 300.dp
private val lineHeight = 11.dp
private val aroundRows = 6.dp
private const val usagePage = "Usage"
private const val pullsPage = "Pull requests"

class ThreadCard {
    var thread by mutableStateOf<String?>(null)
        private set
    var path by mutableStateOf(emptyList<String>())
        private set
    var showsAll by mutableStateOf(false)
        private set
    var turnsOn by mutableStateOf<JSONObject?>(null)
    var button by mutableStateOf(Rect.Zero)
    val isOpen get() = thread != null

    fun open(thread: String) = show(thread)

    fun close() = show(null)

    private fun show(thread: String?) {
        this.thread = thread
        path = emptyList()
        showsAll = false
    }

    fun go(page: String) {
        path = path + page
    }

    fun showAll() {
        showsAll = true
    }

    fun back() {
        when {
            showsAll -> showsAll = false
            path.isNotEmpty() -> path = path.dropLast(1)
            else -> close()
        }
    }

    fun list(gateway: Gateway, at: List<String> = path): JSONObject? {
        var lists = listOfNotNull(gateway.models.obj(thread.orEmpty()))
        var its: JSONObject? = null
        for (name in at) {
            its = lists.find { it.str("name") == name } ?: return null
            lists = its.rows("lists")
        }
        return its
    }

    fun pick(gateway: Gateway, choice: JSONObject) {
        val pick = choice.obj("pick") ?: return
        thread?.let { gateway.ask("pick", "thread" to it, "pick" to pick) }
        path = emptyList()
        showsAll = false
    }

    fun settle(gateway: Gateway) {
        while (isOpen && !hasPage(gateway)) back()
    }

    fun hasPage(gateway: Gateway): Boolean {
        val info = thread?.let(gateway::info) ?: return false
        if (showsAll) return list(gateway)?.obj("all") != null
        return when (path.lastOrNull()) {
            null -> true
            pullsPage -> info.obj("pr")?.rows("each").orEmpty().size > 1
            usagePage -> gateway.state.rows("profiles").any { it.str("id") == info.str("profile") }
            else -> list(gateway) != null
        }
    }

    fun openForShot(gateway: Gateway, thread: String) {
        open(thread)
        for (name in gateway.shotOpens.orEmpty()) {
            if (list(gateway)?.obj("all")?.str("name") == name) showAll() else if (name.isNotEmpty()) go(name)
        }
    }
}

@Composable
fun ThreadCardOver(
    gateway: Gateway, card: ThreadCard, acts: Acts, focus: FocusRequester, openSettings: (String) -> Unit
) {
    val look = LocalLook.current
    val still = LocalStill.current
    val moves = tween<Float>(if (still) 0 else Motion.usual, easing = Motion.curve)
    val sizes = tween<IntSize>(if (still) 0 else Motion.usual, easing = Motion.curve)
    val isShown = card.isOpen && !card.showsAll
    if (isShown) BackHandler(onBack = card::back)
    if (isShown && card.path.lastOrNull() == usagePage) FollowUsage(gateway, "menu")
    card.turnsOn?.let { TurnsOn(gateway, it) { card.turnsOn = null } }
    val isGone = card.isOpen && !card.hasPage(gateway)
    LaunchedEffect(isGone) { if (isGone) card.settle(gateway) }
    AnimatedVisibility(isShown, enter = fadeIn(moves), exit = fadeOut(moves)) {
        if (isShown) TakesFocus(focus, card.path)
        var thread by remember { mutableStateOf(card.thread.orEmpty()) }
        var path by remember { mutableStateOf(card.path) }
        if (isShown) SideEffect {
            thread = card.thread.orEmpty()
            path = card.path
        }
        Canvas(
            Modifier.fillMaxSize().focusProperties { canFocus = false }.clickable(null, null, onClick = card::close)
                .semantics { contentDescription = "Close the menu" }
        ) {
            val lit = Path().apply {
                addRoundRect(RoundRect(card.button.deflate(7.dp.toPx()), CornerRadius(Rounded.control.toPx())))
            }
            clipPath(lit, ClipOp.Difference) { drawRect(look.ink, alpha = 0.6f) }
        }
        val density = LocalDensity.current
        val insets = WindowInsets.systemBars.union(WindowInsets.displayCutout)
        BoxWithConstraints(Modifier.fillMaxSize().windowInsetsPadding(insets).padding(gap)) {
            val (right, top) = with(density) {
                val left = insets.getLeft(this, LocalLayoutDirection.current).toDp() + gap
                val above = insets.getTop(this).toDp() + gap
                card.button.right.toDp() - left to card.button.bottom.toDp() + gap - above
            }
            val left = right.coerceAtMost(maxWidth) - cardWidth
            Box(
                Modifier.offset(left.coerceAtLeast(0.dp), top)
                    .animateEnterExit(
                        scaleIn(moves, 0.94f, TransformOrigin(1f, 0f)), scaleOut(moves, 0.94f, TransformOrigin(1f, 0f))
                    )
                    .width(cardWidth).heightIn(max = (maxHeight - top).coerceAtLeast(0.dp))
                    .clip(RoundedCornerShape(Rounded.popup)).background(look.pop).holdsFocus(focus, card::back)
            ) {
                val info = gateway.info(thread) ?: return@Box
                AnimatedContent(
                    if (isShown) card.path else path,
                    transitionSpec = { fadeIn(moves) togetherWith fadeOut(moves) using SizeTransform { _, _ -> sizes } },
                    contentAlignment = Alignment.TopStart
                ) { at ->
                    val behind = if (isShown && at != card.path) Modifier.clearAndSetSemantics {} else Modifier.semantics {
                        paneTitle = at.lastOrNull() ?: info.str("title")
                    }
                    Column(behind.padding(aroundRows)) { Page(gateway, card, acts, thread, info, at, openSettings) }
                }
            }
        }
    }
}

@Composable
private fun ColumnScope.Page(
    gateway: Gateway, card: ThreadCard, acts: Acts, thread: String, info: JSONObject, at: List<String>,
    openSettings: (String) -> Unit
) {
    val page = at.lastOrNull()
    val list = if (page == null) null else card.list(gateway, at)
    if (page != null) ChoiceHead(page, false, card::back)
    Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
        when {
            page == null -> Menu(gateway, card, acts, thread, info)
            page == pullsPage -> Pulls(gateway, card, info)
            page == usagePage -> UsagePage(gateway, info.str("profile")) {
                card.close()
                openSettings(it)
            }
            list != null -> Models(gateway, card, list)
        }
    }
}

@Composable
private fun Menu(gateway: Gateway, card: ThreadCard, acts: Acts, thread: String, info: JSONObject) {
    val pr = info.obj("pr")
    if (pr != null && pr.rows("each").size > 1) {
        CardLine(pr.str("says"), opens = true, mark = { PullRequestIcon(pr, 18.dp) }) { card.go(pullsPage) }
        Line()
    }
    val models = gateway.models.obj(thread)
    val usage = info.str("profile_says")
    if (models != null) {
        CardLine(models.str("name"), models.str("says"), opens = true, mark = { ChoiceMarkView(models.obj("mark")) }) {
            models.obj("turns_on")?.let { card.turnsOn = it } ?: card.go(models.str("name"))
        }
    } else {
        CardLine("Model", info.str("model_name"), enabled = false, mark = { Icon("cpu", 18.dp) }) {}
    }
    if (usage.isNotEmpty()) {
        val opens = gateway.state.rows("profiles").any { it.str("id") == info.str("profile") }
        CardLine(usagePage, usage, opens, enabled = opens, mark = { Icon("gauge", 18.dp) }) { card.go(usagePage) }
    }
    val spaceView = info.obj("space")?.str("view").orEmpty()
    if (spaceView.isNotEmpty()) {
        val isTranscript = spaceView == "transcript"
        CardLine(
            "View",
            if (isTranscript) "Transcript" else "Summary",
            mark = { Icon(if (isTranscript) "view-transcript" else "view-summary", 18.dp) }
        ) {
            card.close()
            gateway.ask("set_conversation_view", "view" to if (isTranscript) "summary" else "transcript")
        }
    }
    for (group in acts.on(thread, info)) {
        Line()
        for (one in group) CardLine(one.name, mark = { Icon(one.icon, 18.dp) }) {
            card.close()
            one.act()
        }
    }
}

@Composable
private fun Models(gateway: Gateway, card: ThreadCard, list: JSONObject) {
    val lists = list.rows("lists")
    for (choice in list.rows("rows")) {
        ChoiceRow(choice, LocalLook.current.raise3, inThread = true) { card.pick(gateway, choice) }
    }
    list.obj("all")?.let { all ->
        Line()
        CardLine(all.str("name"), all.str("count"), opens = true, mark = { Icon("search", 18.dp) }, action = card::showAll)
    }
    if (lists.isNotEmpty()) Line()
    for (its in lists) {
        CardLine(its.str("name"), its.str("says"), opens = true, mark = { ChoiceMarkView(its.obj("mark")) }) {
            card.go(its.str("name"))
        }
    }
}

@Composable
private fun Pulls(gateway: Gateway, card: ThreadCard, info: JSONObject) {
    for (one in info.obj("pr")?.rows("each").orEmpty()) {
        CardLine(one.str("title"), aboutPull(one), isBelow = true, mark = { PullRequestIcon(one, 18.dp) }) {
            card.close()
            gateway.ask("open_link", "url" to one.str("url"))
        }
    }
}

@Composable
private fun UsagePage(gateway: Gateway, profile: String, openSettings: (String) -> Unit) {
    val (its, others) = gateway.usage?.rows("profiles").orEmpty().partition { it.str("id") == profile }
    val inset = Modifier.padding(horizontal = 12.dp)
    its.firstOrNull()?.let { Box(inset) { ProfileUsage(it) { openSettings("profile:$profile") } } }
    if (others.isEmpty()) return
    OtherProfiles(inset.padding(top = 16.dp, bottom = 4.dp))
    for (other in others) {
        CardLine(other.str("name"), other.str("left"), opens = true, mark = { Icon(other.str("icon"), 18.dp) }) {
            openSettings("profile:${other.str("id")}")
        }
    }
}

@Composable
private fun Line() {
    Box(Modifier.fillMaxWidth().height(lineHeight).padding(horizontal = 12.dp), Alignment.Center) {
        Spacer(Modifier.fillMaxWidth().height(1.dp).background(LocalLook.current.line))
    }
}
