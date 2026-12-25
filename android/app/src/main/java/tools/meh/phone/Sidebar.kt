package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.*
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject

private object Edge {
    val icon = 7.dp
    val indent = 20.dp
    val arrow = 14.dp
    val aroundArrow = 28.dp
    val face = 18.dp
    val iconAlone = icon + (face - Size.iconAlone) / 2
    val words = 33.dp
    val besideIconAlone = words - iconAlone - Size.iconAlone
}

@Composable
fun Sidebar(gateway: Gateway, acts: Acts, trail: Trail, hide: (() -> Unit)? = null) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
    var looking by remember { mutableStateOf(gateway.shot == "jump") }
    var showsReachability by remember { mutableStateOf(gateway.shot == "reachability") }
    var query by remember { mutableStateOf(if (looking) gateway.typed.orEmpty() else "") }
    val typed = query.trim()
    val groups = gateway.found?.takeIf { it.str("typed") == typed }?.rows("groups").orEmpty()
    fun stop() {
        focus.clearFocus()
        looking = false
        query = ""
    }
    fun go(place: Place) {
        stop()
        gateway.ask("chose", "thread" to (place as? Place.Thread)?.id)
        trail.go(place)
    }
    fun found(row: JSONObject) {
        val place = row.obj("place") ?: return
        if (place.has("project") && !place.has("page")) {
            gateway.lastProject = place.str("project")
            gateway.ask("compose", "project" to place.str("project"))
        }
        Place.found(place)?.let(::go)
    }
    LaunchedEffect(typed, gateway.standing) {
        if (typed.isBlank()) gateway.found = null
        else {
            delay(120)
            gateway.ask("jump", "typed" to typed)
        }
    }
    BackHandler(looking) { stop() }
    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.fillMaxWidth().height(Size.bar.grown).padding(start = if (looking) 0.dp else Edge.icon),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (looking) {
                val requester = remember { FocusRequester() }
                val still = LocalStill.current
                LaunchedEffect(Unit) { if (!still) requester.requestFocus() }
                Row(
                    Modifier.height(Size.row).background(if (look.isDark) look.raise else look.ink, RoundedCornerShape(Rounded.card))
                        .padding(start = Edge.iconAlone),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(Edge.besideIconAlone)
                ) {
                    Icon("search", Size.iconAlone)
                    BasicTextField(
                        query, { query = it }, Modifier.weight(1f).focusRequester(requester)
                            .semantics { contentDescription = "Jump to anything" },
                        singleLine = true, textStyle = Type.threadTitle.copy(color = look.text),
                        cursorBrush = SolidColor(look.text),
                        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Go),
                        keyboardActions = KeyboardActions(onGo = { groups.firstOrNull()?.rows("found")?.firstOrNull()?.let(::found) })
                    ) { field ->
                        if (query.isEmpty()) Text("Jump to anything", color = look.quiet, style = Type.threadTitle)
                        field()
                    }
                    IconButton("x", "Stop looking", action = ::stop)
                }
            } else {
                Icon("meh-face", Edge.face, look.text)
                Spacer(Modifier.width(Edge.words - Edge.icon - Edge.face))
                Text("meh", Modifier.weight(1f).semantics { heading() }, color = look.text, style = Type.name)
                Row(Modifier.offset(x = 7.dp)) {
                    IconButton("search", "Jump to anything") { looking = true }
                    if (hide != null) IconButton("panel-left", "Hide the sidebar", action = hide)
                }
            }
        }
        if (typed.isEmpty()) {
            SidebarAction("plus", "New thread", trail.place == Place.New) { go(Place.New) }
        }
        val sections = if (typed.isEmpty()) gateway.state.rows("sections") else groups
        LazyColumn(Modifier.fillMaxWidth().weight(1f), contentPadding = PaddingValues(bottom = Edge.icon)) {
            for (section in sections) {
                val pins = section.str("group") == "pinned"
                item {
                    Spacer(Modifier.height(if (pins) Size.abovePins else Size.aboveProject))
                    if (!pins) Box(Modifier.height(Size.project).padding(horizontal = Edge.icon), contentAlignment = Alignment.CenterStart) {
                        Text(section.str("name"), Modifier.semantics { heading() }, color = look.quiet,
                            style = Type.sans(Size.besideTitle, FontWeight.SemiBold), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                if (typed.isEmpty()) {
                    items(section.rows("rows"), key = { section.str("id") + it.str("thread") }) { row ->
                        val place = Place.Thread(row.str("thread"))
                        ThreadRow(
                            gateway, acts, row, pins, trail.place == place
                        ) { go(place) }
                    }
                } else {
                    items(section.rows("found")) { row -> Result(row) { found(row) } }
                }
            }
            if (sections.isEmpty()) item {
                val line = when {
                    typed.isNotEmpty() -> "No matches."
                    gateway.state.bool("synced") -> "No threads yet."
                    gateway.standing == "connecting" -> "Loading threads…"
                    gateway.standing == "suspended" -> "Threads will show up once this $device is resumed."
                    else -> "Threads will show up once ${gateway.name.ifEmpty { "your gateway" }} is back."
                }
                Text(line, Modifier.padding(Edge.icon), style = Type.threadTitle, color = look.quiet)
            }
        }
        if (!looking) {
            Row(
                Modifier.fillMaxWidth().padding(top = 4.dp).height(TalkSize.besideOthers.height),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(2.dp)
            ) {
                Box(Modifier.weight(1f)) {
                    SidebarAction("settings", "Settings", trail.place is Place.Settings) { go(Place.Settings()) }
                }
                gateway.cutOff(device)?.let { cutOff ->
                    ReachabilityButton(cutOff, gateway.outboxWaiting, showsReachability) { showsReachability = true }
                }
                Box(Modifier.offset(x = 7.dp), contentAlignment = Alignment.Center) {
                    val active = trail.place == Place.Notifications
                    val news = gateway.state.str("news")
                    val updating = gateway.state.str("updating")
                    val label = when (news) {
                        "" -> if (updating.isEmpty()) "Inbox" else "Inbox, updating"
                        "needs_you" -> "Inbox, needs you"
                        else -> "Inbox, new"
                    }
                    IconButton("bell", label, active) { go(Place.Notifications) }
                    if (news.isNotEmpty()) SidebarMark(active) { StateMark(news) }
                    else if (updating.isNotEmpty()) SidebarMark(active) { BellUpdate(updating) }
                }
            }
            if (showsReachability) ReachabilitySheet(gateway) { showsReachability = false }
        }
    }
}

@Composable
private fun SidebarAction(icon: String, label: String, active: Boolean, needs: Boolean = false, action: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().height(Size.thread).pick(active, look).press(action = action).padding(start = Edge.iconAlone, end = 7.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Edge.besideIconAlone)
    ) {
        Icon(icon, Size.iconAlone)
        Text(label, Modifier.weight(1f), style = Type.threadTitle, color = if (active) look.text else look.quiet)
        if (needs) StateMark("needs_you")
    }
}

private fun Modifier.pick(active: Boolean, look: Look, corner: Dp = Rounded.card) = if (active) {
    background(look.pick, RoundedCornerShape(corner)).semantics { selected = true }
} else this

@Composable
private fun ThreadRow(
    gateway: Gateway,
    acts: Acts,
    row: JSONObject,
    pins: Boolean,
    active: Boolean,
    choose: () -> Unit
) {
    val look = LocalLook.current
    val depth = row.optInt("depth")
    val isTop = depth == 0
    val goesOn = row.bool("goes_on")
    val height = if (isTop) Size.thread else Size.subthread
    val around = if (isTop) 4.dp else 1.dp
    val below = if (isTop && goesOn) 0.dp else around
    val bold = row.bool("for_you")
    val state = row.str("state")
    var menu by remember { mutableStateOf(false) }
    Box(Modifier.padding(top = Size.betweenThreads, bottom = if (isTop || goesOn) 0.dp else Size.belowFamily)) {
        Row(
            Modifier.height(height - around + below).fillMaxWidth()
                .combinedClickable(
                    interactionSource = remember { MutableInteractionSource() }, indication = null,
                    onClick = choose, onLongClick = { menu = true }
                ).semantics { stateDescription = row.str("says") }
                .padding(top = around, bottom = below).pick(active, look, Rounded.control)
                .padding(start = Edge.icon + Edge.indent * depth, end = 7.dp).fillMaxHeight(),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    row.str("title"), Modifier.weight(1f, fill = false),
                    color = if (active || bold) look.text else if (isTop) look.thread else look.quiet,
                    style = if (bold) Type.threadTitle.copy(fontWeight = FontWeight.SemiBold) else Type.threadTitle,
                    maxLines = 1, overflow = TextOverflow.Ellipsis
                )
                if (row.bool("can_fold")) FoldButton(row) { gateway.ask("fold", "thread" to row.str("thread")) }
            }
            Beside(row.str("beside"))
            if (row.str("detail").isNotEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically) {
                row.obj("pr")?.let { PullRequestIcon(it) }
                Beside(row.str("detail"))
            }
            if (pins && isTop && state == "quiet") Box(Modifier.width(Size.icon), contentAlignment = Alignment.Center) {
                Icon("pin", 12.dp, look.faint)
            } else if (state != "quiet") StateMark(state, row.bool("working"))
        }
        if (!isTop) Icon(
            "bent-line", color = look.branch,
            modifier = Modifier.padding(start = Edge.icon + Edge.indent * (depth - 1) + 1.dp, top = (height - Size.icon) / 2)
        )
        ThreadMenu(gateway, acts, row.str("thread"), menu) { menu = false }
    }
}

@Composable
private fun FoldButton(row: JSONObject, fold: () -> Unit) {
    val folded = row.bool("folded")
    val angle by animateFloatAsState(
        if (folded) -90f else 0f,
        tween(if (LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
    )
    Box(
        Modifier.width(Edge.aroundArrow).fillMaxHeight().press(action = fold).semantics {
            contentDescription = "Subthreads of ${row.str("title")}"
            stateDescription = if (folded) "Folded" else "Unfolded"
        },
        contentAlignment = Alignment.Center
    ) {
        Icon("chevron-down", Edge.arrow, LocalLook.current.faint, Modifier.rotate(angle))
    }
}

@Composable
private fun Beside(words: String, modifier: Modifier = Modifier.widthIn(max = 96.dp)) {
    if (words.isNotEmpty()) Text(words, modifier, color = LocalLook.current.faint,
        style = Type.besideTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

@Composable
private fun Result(row: JSONObject, choose: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.thread).press(action = choose).padding(horizontal = 7.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (!row.isNull("icon")) Icon(row.str("icon")) else StateMark(row.str("state"), row.bool("working"))
        val title = @Composable { modifier: Modifier ->
            Text(row.str("title"), modifier, color = if (row.bool("archived")) look.quiet else look.text,
                style = Type.threadTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (LocalDensity.current.isLargeText) Column(Modifier.weight(1f).padding(vertical = 5.dp)) {
            title(Modifier)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Beside(row.str("detail"), Modifier.weight(1f, fill = false))
                Beside(row.str("age"), Modifier)
            }
        } else {
            title(Modifier.weight(1f))
            Beside(row.str("detail"))
            Beside(row.str("age"))
        }
    }
}

@Composable
private fun SidebarMark(active: Boolean, mark: @Composable () -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.offset(x = 8.dp, y = (-8).dp).size(11.dp)
            .background(if (active) look.pick else look.rail, CircleShape),
        contentAlignment = Alignment.Center
    ) { mark() }
}

@Composable
private fun ReachabilityButton(name: String, waiting: Int, active: Boolean, action: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.offset(x = 7.dp).pick(active, look).press(action = action)
            .clearAndSetSemantics {
                contentDescription = if (waiting > 0) "$name, $waiting waiting" else name
                selected = active
            }
            .sizeIn(minWidth = Size.row, minHeight = Size.row).padding(horizontal = if (waiting > 0) 8.dp else 0.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterHorizontally)
    ) {
        Box(contentAlignment = Alignment.Center) {
            Icon("unplug", Size.iconAlone, color = if (active) look.text else look.quiet)
            SidebarMark(active) { StateMark("failed") }
        }
        if (waiting > 0) {
            Text(waiting.toString(), style = Type.besideTitle.copy(fontFeatureSettings = "tnum"), color = look.quiet)
        }
    }
}
