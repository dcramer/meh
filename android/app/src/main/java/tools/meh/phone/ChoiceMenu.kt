package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.*
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private val gap = 8.dp
private val cardWidth = 290.dp
private val lineHeight = 11.dp
private val aroundRows = 6.dp

class Choosing(private val gateway: Gateway) {
    var isOpen by mutableStateOf(false)
        private set
    var path by mutableStateOf(emptyList<String>())
        private set
    var showsAll by mutableStateOf(false)
        private set
    var title by mutableStateOf(Rect.Zero)
    var turnsOn by mutableStateOf<JSONObject?>(null)

    val lists: List<JSONObject> get() = if (isOpen) gateway.start?.rows("lists").orEmpty() else emptyList()

    val current: JSONObject?
        get() {
            var its: JSONObject? = null
            for (name in path) its = (its?.rows("lists") ?: lists).find { it.str("name") == name }
            return its
        }

    fun open() = show(true)

    private fun show(opens: Boolean) {
        isOpen = opens
        path = emptyList()
        showsAll = false
    }

    fun go(list: JSONObject) {
        val its = list.obj("turns_on")
        if (its == null) path = path + list.str("name") else {
            close()
            turnsOn = its
        }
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

    fun openForShot(lists: List<String>) {
        open()
        for (name in lists) {
            if (current?.obj("all")?.str("name") == name) showAll() else if (name.isNotEmpty()) path = path + name
        }
    }

    fun close() = show(false)

    fun pick(choice: JSONObject) {
        val pick = choice.obj("pick") ?: return
        gateway.trouble = null
        gateway.ask("pick", "pick" to pick)
        showsAll = false
        if (lists.size > 1) path = emptyList() else close()
    }
}

private class ChoiceCard(val list: JSONObject?, val lists: List<JSONObject>, val isFirst: Boolean, row: Dp) {
    val name = list?.str("name").orEmpty().ifEmpty { "Start in" }
    val rows = list?.rows("rows").orEmpty()
    val all = list?.obj("all")
    val hasLine = rows.isNotEmpty() && lists.isNotEmpty()
    private val rowHeight = row
    private val toLists = row * (rows.size + 1 + (if (all == null) 0 else 1)) +
        lineHeight * ((if (all == null) 0 else 1) + (if (hasLine) 1 else 0))
    val height = toLists + row * lists.size + aroundRows * 2

    fun top(of: String) = toLists + rowHeight * lists.indexOfFirst { it.str("name") == of }.coerceAtLeast(0)
}

private fun Choosing.cards(row: Dp): List<ChoiceCard> {
    var within = lists
    val cards = mutableListOf<ChoiceCard>()
    if (isOpen && within.isNotEmpty()) cards += ChoiceCard(null, within, true, row)
    for (name in path) {
        val its = within.find { it.str("name") == name } ?: break
        within = its.rows("lists")
        cards += ChoiceCard(its, within, cards.isEmpty(), row)
    }
    return cards
}

private class LastShown {
    var depth = 0
    val cards = mutableListOf<ChoiceCard>()

    fun see(now: List<ChoiceCard>) {
        depth = now.size
        now.forEachIndexed { at, card -> if (at < cards.size) cards[at] = card else cards += card }
    }
}

@Composable
fun ChoiceMenu(gateway: Gateway, choosing: Choosing, focus: FocusRequester) {
    val look = LocalLook.current
    val isShown = choosing.isOpen && !choosing.showsAll
    val moves = tween<Float>(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    val row = choiceRowHeight()
    BackHandler(isShown, choosing::back)
    choosing.turnsOn?.let { TurnsOn(gateway, it) { choosing.turnsOn = null } }
    AnimatedVisibility(isShown, enter = fadeIn(moves), exit = fadeOut(moves)) {
        if (isShown) TakesFocus(focus, choosing.path)
        val last = remember { LastShown() }
        val now = if (isShown) choosing.cards(row) else emptyList()
        if (isShown) last.see(now)
        Canvas(
            Modifier.fillMaxSize().focusProperties { canFocus = false }.clickable(null, null, onClick = choosing::close)
                .semantics { contentDescription = "Close the menu" }
        ) {
            val lit = choosing.title
            clipRect(lit.left, lit.top, lit.right, lit.bottom, ClipOp.Difference) { drawRect(look.ink, alpha = 0.6f) }
        }
        val density = LocalDensity.current
        val insets = WindowInsets.safeDrawing
        val corner = with(density) {
            DpOffset(insets.getLeft(this, LocalLayoutDirection.current).toDp() + gap, insets.getTop(this).toDp() + gap)
        }
        BoxWithConstraints(Modifier.fillMaxSize().safeDrawingPadding().padding(gap)) {
            val left = with(density) { choosing.title.left.toDp() } - gap - corner.x
            var from = with(density) { choosing.title.bottom.toDp() } + gap - corner.y
            last.cards.forEachIndexed { at, card ->
                val top = from.coerceAtMost(maxHeight - card.height).coerceAtLeast(0.dp)
                last.cards.getOrNull(at + 1)?.let { from = top + card.top(it.name) }
                key(at) {
                    val state = remember { MutableTransitionState(false) }
                    state.targetState = at < now.size
                    AnimatedVisibility(
                        state,
                        Modifier.offset(left.coerceAtMost(maxWidth - cardWidth).coerceAtLeast(0.dp), top),
                        enter = fadeIn(moves) + scaleIn(moves, 0.94f, TransformOrigin(0.5f, 0f)),
                        exit = fadeOut(moves) + scaleOut(moves, 0.94f, TransformOrigin(0.5f, 0f))
                    ) {
                        Card(choosing, card, card.height.coerceAtMost(maxHeight), (last.depth - 1 - at).coerceAtLeast(0), focus)
                    }
                }
            }
        }
    }
}

@Composable
fun TurnsOn(gateway: Gateway, its: JSONObject, done: () -> Unit) {
    DisposableEffect(its.str("key")) { onDispose { gateway.ask("look_at_key", "key" to JSONObject.NULL) } }
    Sheet(done, large = true) { ModelsPage(gateway, its.str("key"), its.str("name"), done) }
}

@Composable
private fun Card(choosing: Choosing, card: ChoiceCard, height: Dp, behind: Int, focus: FocusRequester) {
    val look = LocalLook.current
    val moves = tween<Float>(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    val smaller by animateFloatAsState(1f - behind * 0.05f, moves)
    val darker by animateFloatAsState((behind * 0.3f).coerceAtMost(0.6f), moves)
    val isBehind = if (behind > 0) Modifier.clearAndSetSemantics {} else Modifier.semantics {
        paneTitle = card.name.ifEmpty { "New thread" }
    }
    val focuses = if (behind > 0) Modifier.leadsTo(focus) else Modifier.holdsFocus(focus, choosing::back)
    Box(
        isBehind.then(focuses).scale(smaller).size(cardWidth, height).clip(RoundedCornerShape(Rounded.popup)).background(look.pop)
    ) {
        Column(Modifier.padding(aroundRows)) {
            ChoiceHead(card.name, card.isFirst, if (card.isFirst) choosing::close else choosing::back)
            Column(Modifier.verticalScroll(key(card.name) { rememberScrollState() })) {
                for (choice in card.rows) ChoiceRow(choice, look.raise3) { choosing.pick(choice) }
                card.all?.let { all ->
                    Line()
                    ChoiceLine(json("icon" to "search"), all.str("name"), all.str("count"), action = choosing::showAll)
                }
                if (card.hasLine) Line()
                for (list in card.lists) {
                    ChoiceLine(list.obj("mark"), list.str("name"), list.str("says")) { choosing.go(list) }
                }
            }
        }
        if (darker > 0f) {
            val close = if (behind > 0) Modifier.pointerInput(choosing) { detectTapGestures { choosing.close() } } else Modifier
            Spacer(close.matchParentSize().background(look.ink.copy(alpha = darker)))
        }
    }
}

@Composable
private fun Line() {
    Box(Modifier.fillMaxWidth().height(lineHeight).padding(horizontal = 12.dp), Alignment.Center) {
        Spacer(Modifier.fillMaxWidth().height(1.dp).background(LocalLook.current.line))
    }
}
