package tools.meh.phone

import android.animation.ValueAnimator
import androidx.activity.compose.BackHandler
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONArray
import org.json.JSONObject

@Composable
fun Sidebar(gateway: Gateway, choosing: Choosing, trail: Trail, hide: (() -> Unit)? = null) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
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
        trail.go(place)
    }
    fun found(row: JSONObject) {
        val place = row.obj("place") ?: return
        if (place.has("project")) gateway.lastProject = place.str("project")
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
            Modifier.fillMaxWidth().height(Size.bar).padding(start = if (looking) 0.dp else 9.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (looking) {
                val requester = remember { FocusRequester() }
                val still = LocalStill.current
                LaunchedEffect(Unit) { if (!still) requester.requestFocus() }
                Row(
                    Modifier.height(Size.row).background(if (look.isDark) look.raise else look.ink, RoundedCornerShape(Rounded.card))
                        .padding(start = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon("search")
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
                Icon("meh-face", 18.dp, look.text)
                Spacer(Modifier.width(7.dp))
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
        LazyColumn(Modifier.fillMaxWidth().weight(1f), contentPadding = PaddingValues(bottom = 9.dp)) {
            for (section in sections) {
                val pins = section.str("group") == "pinned"
                item {
                    Spacer(Modifier.height(if (pins) Size.abovePins else Size.aboveProject))
                    if (!pins) Box(Modifier.height(Size.project).padding(horizontal = 9.dp), contentAlignment = Alignment.CenterStart) {
                        Text(section.str("name"), Modifier.semantics { heading() }, color = look.quiet,
                            style = Type.sans(Size.besideTitle, FontWeight.SemiBold), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                if (typed.isEmpty()) {
                    items(section.rows("rows"), key = { section.str("id") + it.str("thread") }) { row ->
                        val place = Place.Thread(row.str("thread"))
                        ThreadRow(gateway, choosing, row, pins, trail.place == place) { go(place) }
                    }
                } else {
                    items(section.rows("found")) { row -> Result(row) { found(row) } }
                }
            }
            if (sections.isEmpty()) item {
                val line = when {
                    typed.isNotEmpty() -> "No matches."
                    gateway.state.bool("synced") -> "No threads yet. Start one, and it shows up here."
                    gateway.standing == "connecting" -> "Loading threads…"
                    else -> "Threads will show up once ${gateway.name.ifEmpty { "your gateway" }} is back."
                }
                Text(line, Modifier.padding(9.dp), style = Type.threadTitle, color = look.quiet)
            }
        }
        if (!looking) {
            val signIns = gateway.state.obj("sign_ins")
            val line = signIns?.str("line").orEmpty()
            if (line.isNotEmpty()) {
                val icon = signIns?.rows("rows")?.singleOrNull()?.str("icon") ?: "log-in"
                Spacer(Modifier.height(8.dp))
                SidebarAction(icon, line, false, true) { gateway.showSignIns() }
            }
            Row(
                Modifier.fillMaxWidth().padding(top = if (line.isEmpty()) 8.dp else 0.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(2.dp)
            ) {
                Box(Modifier.weight(1f)) {
                    SidebarAction("settings", "Settings", trail.place is Place.Settings) { go(Place.Settings()) }
                }
                if (gateway.hasReachabilityIssue) {
                    ReachabilityButton(gateway.outboxWaiting, showsReachability) { showsReachability = true }
                }
                Box(Modifier.offset(x = 7.dp), contentAlignment = Alignment.Center) {
                    val active = trail.place == Place.Notifications
                    val news = gateway.state.str("news")
                    val label = when (news) {
                        "" -> "Notifications"
                        "needs_you" -> "Notifications, needs you"
                        else -> "Notifications, new"
                    }
                    IconButton("bell", label, active) { go(Place.Notifications) }
                    if (news.isNotEmpty()) SidebarMark(news, active)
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
        Modifier.fillMaxWidth().height(Size.thread).pick(active, look).press(action = action).padding(horizontal = 7.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Icon(icon)
        Text(label, Modifier.weight(1f), style = Type.threadTitle, color = if (active) look.text else look.quiet)
        if (needs) StateMark("needs_you")
    }
}

private fun Modifier.pick(active: Boolean, look: Look) = if (active) {
    background(look.pick, RoundedCornerShape(Rounded.card)).semantics { selected = true }
} else this

@Composable
private fun ThreadRow(gateway: Gateway, choosing: Choosing, row: JSONObject, pins: Boolean, active: Boolean, choose: () -> Unit) {
    val look = LocalLook.current
    val branches = row.optJSONArray("branches_go_on") ?: JSONArray()
    val depth = branches.length()
    val bold = row.bool("for_you")
    val state = row.str("state")
    val lit = state == "working" && row.bool("working") && ValueAnimator.areAnimatorsEnabled()
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.padding(top = Size.betweenThreads).height(if (depth == 0) Size.thread else Size.subthread)
                .fillMaxWidth().pick(active, look).branches(branches, look.branch)
                .combinedClickable(
                    interactionSource = remember { MutableInteractionSource() }, indication = null,
                    onClick = choose, onLongClick = { menu = true }
                ).semantics { stateDescription = row.str("says") }.padding(start = (9 + 20 * depth).dp, end = 7.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            WorkingWords(
                row.str("title"), lit, if (active || bold) look.text else if (depth == 0) look.thread else look.quiet,
                if (bold) Type.threadTitle.copy(fontWeight = FontWeight.SemiBold) else Type.threadTitle, Modifier.weight(1f)
            )
            Beside(row.str("beside"))
            if (row.str("detail").isNotEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically) {
                row.obj("pr")?.let { PullRequestIcon(it) }
                Beside(row.str("detail"))
            }
            if (pins && depth == 0 && state == "quiet") Box(Modifier.width(Size.icon), contentAlignment = Alignment.Center) {
                Icon("pin", 12.dp, look.faint)
            } else if (state != "quiet" && !lit) StateMark(state, row.bool("working"))
        }
        ThreadMenu(gateway, choosing, row.str("thread"), menu) { menu = false }
    }
}

private fun Modifier.branches(lines: JSONArray, color: Color) = drawBehind {
    val path = Path()
    val top = -Size.betweenThreads.toPx()
    for (level in 0 until lines.length()) {
        val x = (14.5f + 20 * level).dp.toPx()
        if (lines.optBoolean(level)) {
            path.moveTo(x, top)
            path.lineTo(x, size.height)
        }
        if (level == lines.length() - 1) {
            path.moveTo(x, top)
            path.lineTo(x, center.y - 5.dp.toPx())
            path.quadraticTo(x, center.y, x + 5.dp.toPx(), center.y)
            path.lineTo(x + 10.dp.toPx(), center.y)
        }
    }
    drawPath(path, color, style = Stroke(1.dp.toPx()))
}

@Composable
private fun Beside(words: String) {
    if (words.isNotEmpty()) Text(words, Modifier.widthIn(max = 96.dp), color = LocalLook.current.faint,
        style = Type.besideTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

@Composable
private fun Result(row: JSONObject, choose: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().height(Size.thread).press(action = choose).padding(horizontal = 7.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (!row.isNull("icon")) Icon(row.str("icon")) else StateMark(row.str("state"), row.bool("working"))
        Text(row.str("title"), Modifier.weight(1f), color = if (row.bool("archived")) look.quiet else look.text,
            style = Type.threadTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Beside(row.str("detail"))
        Beside(row.str("age"))
    }
}

@Composable
private fun SidebarMark(state: String, active: Boolean) {
    val look = LocalLook.current
    Box(
        Modifier.offset(x = 7.dp, y = (-7).dp).size(11.dp)
            .background(if (active) look.pick else look.rail, CircleShape),
        contentAlignment = Alignment.Center
    ) { StateMark(state) }
}

@Composable
private fun ReachabilityButton(waiting: Int, active: Boolean, action: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.offset(x = 7.dp).pick(active, look).press(action = action)
            .clearAndSetSemantics {
                contentDescription = if (waiting > 0) "Gateway unreachable, $waiting waiting" else "Gateway unreachable"
                selected = active
            }
            .sizeIn(minWidth = Size.row, minHeight = Size.row).padding(horizontal = if (waiting > 0) 8.dp else 0.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterHorizontally)
    ) {
        Box(contentAlignment = Alignment.Center) {
            Icon("unplug", color = if (active) look.text else look.quiet)
            SidebarMark("failed", active)
        }
        if (waiting > 0) {
            Text(waiting.toString(), style = Type.besideTitle.copy(fontFeatureSettings = "tnum"), color = look.quiet)
        }
    }
}
