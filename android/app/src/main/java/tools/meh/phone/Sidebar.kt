package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.*
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject

private object Edge {
    val icon = 7.dp
    val face = 18.dp
    val markGap = 8.dp
    val indent = 20.dp
    val words = 33.dp
}

@OptIn(ExperimentalFoundationApi::class)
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
    val pages = gateway.state.rows("pages")
    val threadSections = gateway.state.rows("sections")
    val listState = rememberLazyListState()
    val fieldGround = if (look.isDark) look.raise else look.ink
    val barHeight = TalkSize.besideOthers.height
    val requester = remember { FocusRequester() }

    val visibleWorking by remember(threadSections) {
        derivedStateOf {
            val visibleKeys = listState.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }.toSet()
            val ordered = mutableListOf<String>()
            for (section in threadSections) {
                val sid = section.str("id")
                for (row in section.rows("rows")) {
                    val thread = row.str("thread")
                    if (row.str("state") == "working" && row.bool("working") &&
                        visibleKeys.contains("row:$sid:$thread") && !ordered.contains(thread)
                    ) {
                        ordered.add(thread)
                    }
                }
            }
            ordered
        }
    }

    val visibleFoundWorking by remember(groups) {
        derivedStateOf {
            val visibleKeys = listState.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }.toSet()
            val ordered = mutableListOf<String>()
            for (group in groups) {
                val name = group.str("name")
                group.rows("found").forEachIndexed { idx, row ->
                    val key = "found:$name:$idx"
                    if (row.isNull("icon") && row.str("state") == "working" && row.bool("working") &&
                        visibleKeys.contains(key) && !ordered.contains(key)
                    ) {
                        ordered.add(key)
                    }
                }
            }
            ordered
        }
    }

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
            Modifier.fillMaxWidth().height(Size.bar.grown).padding(start = Edge.icon),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Icon(if (gateway.hasConnectionBox) "meh-face-asleep" else "meh-face", Edge.face, look.text)
            Spacer(Modifier.width(Edge.words - Edge.icon - Edge.face))
            Text("meh", Modifier.weight(1f).semantics { heading() }, color = look.text, style = Type.name)
            Row(Modifier.offset(x = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                if (gateway.isSuspended) {
                    gateway.cutOff(device)?.let { cutOff ->
                        ReachabilityButton(cutOff, gateway.outboxWaiting, showsReachability) { showsReachability = true }
                    }
                }
                IconButton("settings", "Settings", trail.place is Place.Settings) { go(Place.Settings()) }
                if (hide != null) IconButton("panel-left", "Hide the sidebar", action = hide)
            }
        }
        if (gateway.hasConnectionBox) {
            ConnectionBox(gateway, device) { showsReachability = true }
            Spacer(Modifier.height(4.dp))
        }
        LazyColumn(
            Modifier.fillMaxWidth().weight(1f),
            state = listState,
            contentPadding = PaddingValues(bottom = Edge.icon)
        ) {
            if (typed.isEmpty()) {
                if (pages.isNotEmpty()) {
                    item(key = "pages-top") { Spacer(Modifier.height(4.dp)) }
                    items(pages, key = { "page:" + it.str("id") }) { page ->
                        val target = page.obj("place")?.let(Place::found)
                        PageRow(page, target != null && trail.place == target) {
                            target?.let(::go)
                        }
                    }
                }
                threadSections.forEachIndexed { index, section ->
                    val pins = section.str("group") == "pinned"
                    val sid = section.str("id")
                    if (index > 0 || pages.isNotEmpty()) {
                        item(key = "gap:$sid") { Spacer(Modifier.height(Size.aboveProject)) }
                    }
                    stickyHeader(key = "head:$sid") {
                        SectionHeading(section.str("name"))
                    }
                    items(section.rows("rows"), key = { "row:$sid:" + it.str("thread") }) { row ->
                        val thread = row.str("thread")
                        val place = Place.Thread(thread)
                        val turnIndex = visibleWorking.indexOf(thread).coerceAtLeast(0)
                        val turnCount = visibleWorking.size.coerceAtLeast(1)
                        ThreadRow(
                            gateway, acts, row, pins, trail.place == place, turnIndex, turnCount
                        ) { go(place) }
                    }
                }
                if (threadSections.isEmpty() && pages.isEmpty()) item(key = "empty") {
                    val line = when {
                        gateway.state.bool("synced") -> "No threads yet."
                        gateway.standing == "connecting" -> "Loading threads…"
                        gateway.standing == "suspended" -> "Threads will show up once this $device is resumed."
                        else -> "Threads will show up once ${gateway.name.ifEmpty { "your gateway" }} is back."
                    }
                    Text(line, Modifier.padding(Edge.icon), style = Type.threadTitle, color = look.quiet)
                }
            } else {
                groups.forEachIndexed { index, group ->
                    val name = group.str("name")
                    if (index > 0) {
                        item(key = "fgap:$name") { Spacer(Modifier.height(Size.aboveProject)) }
                    }
                    stickyHeader(key = "fhead:$name") { SectionHeading(name) }
                    val items = group.rows("found")
                    items(items.size, key = { idx -> "found:$name:$idx" }) { idx ->
                        val row = items[idx]
                        val key = "found:$name:$idx"
                        val turnIndex = visibleFoundWorking.indexOf(key).coerceAtLeast(0)
                        val turnCount = visibleFoundWorking.size.coerceAtLeast(1)
                        Result(row, turnIndex, turnCount) { found(row) }
                    }
                }
                if (groups.isEmpty()) item(key = "no-matches") {
                    Text("No matches.", Modifier.padding(Edge.icon), style = Type.threadTitle, color = look.quiet)
                }
            }
        }
        Row(
            Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 8.dp).height(barHeight),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            val showClear = looking || query.isNotEmpty()
            Row(
                Modifier.weight(1f).fillMaxHeight()
                    .background(fieldGround, CircleShape)
                    .padding(start = 14.dp, end = if (showClear) 2.dp else 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon("search", Size.iconAlone)
                BasicTextField(
                    query,
                    { query = it },
                    Modifier.weight(1f)
                        .focusRequester(requester)
                        .onFocusChanged { state ->
                            if (state.isFocused) looking = true
                            else if (query.isEmpty()) looking = false
                        }
                        .semantics { contentDescription = "Jump to anything" },
                    singleLine = true,
                    textStyle = Type.threadTitle.copy(color = look.text),
                    cursorBrush = SolidColor(look.text),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { groups.firstOrNull()?.rows("found")?.firstOrNull()?.let(::found) })
                ) { field ->
                    if (query.isEmpty()) Text("Jump to anything", color = look.quiet, style = Type.threadTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    field()
                }
                if (showClear) IconButton("x", "Stop looking", action = ::stop)
            }
            if (!looking) {
                BellCircle(gateway, trail.place == Place.Notifications, barHeight, fieldGround) {
                    go(Place.Notifications)
                }
                Box(
                    Modifier.size(barHeight).clip(CircleShape)
                        .background(look.text, CircleShape)
                        .press { go(Place.New) }
                        .semantics {
                            contentDescription = "New thread"
                            if (trail.place == Place.New) selected = true
                        },
                    contentAlignment = Alignment.Center
                ) {
                    Icon("square-pen", Size.iconAlone, look.ink)
                }
            }
        }
        if (showsReachability) ReachabilitySheet(gateway) { showsReachability = false }
    }
}

@Composable
private fun SectionHeading(name: String) {
    val look = LocalLook.current
    Box(
        Modifier.fillMaxWidth().height(Size.project.grown)
            .background(look.rail)
            .padding(horizontal = Edge.icon),
        contentAlignment = Alignment.CenterStart
    ) {
        Text(
            name,
            Modifier.semantics { heading() },
            color = look.text,
            style = Type.barTitle,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun PageRow(page: JSONObject, active: Boolean, action: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.thread.grown)
            .padding(top = Size.betweenThreads)
            .pick(active, look, Rounded.control)
            .press(action = action)
            .padding(horizontal = Edge.icon),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Edge.markGap)
    ) {
        Box(Modifier.width(Size.markColumn), contentAlignment = Alignment.Center) {
            Icon(page.str("icon"), Size.markColumn, if (active) look.text else look.quiet)
        }
        Text(
            page.str("name"),
            Modifier.weight(1f),
            style = Type.threadTitle,
            color = if (active) look.text else look.thread,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun BellCircle(gateway: Gateway, active: Boolean, size: Dp, ground: Color, action: () -> Unit) {
    val look = LocalLook.current
    val fill = if (active) look.pick else ground
    val news = gateway.state.str("news")
    val updating = gateway.state.str("updating")
    val label = when (news) {
        "" -> if (updating.isEmpty()) "Inbox" else "Inbox, updating"
        "needs_you" -> "Inbox, needs you"
        else -> "Inbox, new"
    }
    Box(
        Modifier.size(size).clip(CircleShape)
            .background(fill, CircleShape)
            .press(action = action)
            .semantics {
                contentDescription = label
                if (active) selected = true
            },
        contentAlignment = Alignment.Center
    ) {
        Icon("bell", Size.iconAlone, if (active) look.text else look.quiet)
        if (news.isNotEmpty()) {
            Box(
                Modifier.offset(x = 8.dp, y = (-8).dp).size(11.dp).background(fill, CircleShape),
                contentAlignment = Alignment.Center
            ) { StateMark(news) }
        } else if (updating.isNotEmpty()) {
            Box(
                Modifier.offset(x = 8.dp, y = (-8).dp).size(12.dp).background(fill, CircleShape),
                contentAlignment = Alignment.Center
            ) { BellUpdate(updating) }
        }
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
    turnIndex: Int,
    turnCount: Int,
    choose: () -> Unit
) {
    val look = LocalLook.current
    val depth = row.optInt("depth")
    val isTop = depth == 0
    val isPin = pins && isTop
    val goesOn = row.bool("goes_on")
    val height = when {
        isPin -> Size.pinnedThread
        isTop -> Size.thread
        else -> Size.subthread
    }
    val bold = row.bool("for_you")
    val state = row.str("state")
    val titleStyle = if (isTop) Type.threadTitle else Type.reading
    val rest = if (isTop) look.thread else look.quiet
    val project = row.str("project")
    val detail = row.str("detail")
    val pr = row.obj("pr")
    var menu by remember { mutableStateOf(false) }

    Box(Modifier.padding(top = Size.betweenThreads, bottom = if (isTop || goesOn) 0.dp else Size.belowFamily)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = height.grown)
                .pick(active, look, Rounded.control)
                .combinedClickable(
                    interactionSource = remember { MutableInteractionSource() }, indication = null,
                    onClick = choose, onLongClick = { menu = true }
                ).semantics { stateDescription = row.str("says") }
                .padding(start = Edge.icon + Edge.indent * depth, end = Edge.icon)
                .padding(vertical = if (isPin) 9.dp else 0.dp),
            verticalAlignment = if (isPin) Alignment.Top else Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(Edge.markGap)
        ) {
            Box(Modifier.padding(top = if (isPin) 2.dp else 0.dp)) {
                StateMark(state, row.bool("working"), turnIndex, turnCount, Size.markColumn)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        row.str("title"),
                        Modifier.weight(1f),
                        color = if (active || bold) look.text else rest,
                        style = if (bold) titleStyle.copy(fontWeight = FontWeight.SemiBold) else titleStyle,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    if (!isTop && project.isNotEmpty()) {
                        Beside(project)
                    }
                    if (pr != null || detail.isNotEmpty()) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            pr?.let { PullRequestIcon(it) }
                            Beside(detail, Modifier)
                        }
                    }
                }
                if (isPin && project.isNotEmpty()) {
                    Text(
                        project,
                        color = look.quiet,
                        style = Type.besideTitle,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
        ThreadMenu(gateway, acts, row.str("thread"), menu) { menu = false }
    }
}

@Composable
private fun Beside(words: String, modifier: Modifier = Modifier.widthIn(max = 96.dp)) {
    if (words.isNotEmpty()) Text(
        words,
        modifier,
        color = LocalLook.current.faint,
        style = Type.besideTitle.copy(fontFeatureSettings = "tnum"),
        maxLines = 1,
        overflow = TextOverflow.Ellipsis
    )
}

@Composable
private fun Result(row: JSONObject, turnIndex: Int, turnCount: Int, choose: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.thread.grown).press(action = choose).padding(horizontal = Edge.icon),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Edge.markGap)
    ) {
        if (!row.isNull("icon")) {
            Box(Modifier.width(Size.markColumn), contentAlignment = Alignment.Center) {
                Icon(row.str("icon"))
            }
        } else {
            StateMark(row.str("state"), row.bool("working"), turnIndex, turnCount, Size.markColumn)
        }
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
            Beside(row.str("age"), Modifier)
        }
    }
}

@Composable
private fun ConnectionBox(gateway: Gateway, device: String, action: () -> Unit) {
    val look = LocalLook.current
    val context = LocalContext.current
    val isNoInternet = gateway.standing == "offline" && !gateway.isNetworkSatisfied
    val isTooOld = gateway.standing == "too_old"
    val iconName = if (isTooOld) "download" else "unplug"
    val iconColor = if (isTooOld) look.needsYou else look.failed
    val words = if (isNoInternet) "No internet" else gateway.cutOff(device) ?: "Can't reach ${gateway.name.ifEmpty { "your gateway" }}"
    val unsent = if (!isTooOld && gateway.outboxWaiting > 0) "${gateway.outboxWaiting} unsent" else null
    val description = if (unsent != null) "$words, $unsent" else words
    val ground = if (look.isDark) look.raise else look.raise2

    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row.grown)
            .background(ground, RoundedCornerShape(14.dp)),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = Size.row.grown)
                .press(action = action)
                .clearAndSetSemantics { contentDescription = description },
            verticalAlignment = Alignment.CenterVertically
        ) {
            Box(
                Modifier.padding(start = Edge.icon, end = Edge.markGap).width(Size.markColumn),
                contentAlignment = Alignment.Center
            ) {
                Icon(iconName, Size.markColumn, iconColor)
            }
            Text(
                words,
                Modifier.weight(1f),
                style = Type.reading,
                color = look.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            if (unsent != null) {
                Text(
                    unsent,
                    Modifier.padding(start = 8.dp),
                    style = Type.besideTitle.copy(fontFeatureSettings = "tnum"),
                    color = look.quiet,
                    maxLines = 1
                )
            }
            if (!isTooOld && !isNoInternet) {
                Box(Modifier.padding(start = 6.dp, end = 10.dp), contentAlignment = Alignment.Center) {
                    Icon("chevron-right", 16.dp, look.quiet)
                }
            } else if (!isTooOld) {
                Spacer(Modifier.width(14.dp))
            }
        }
        if (isTooOld) {
            Box(
                Modifier.heightIn(min = Size.row.grown)
                    .press { openAppUpdate(context) }
                    .padding(start = 8.dp, end = 6.dp),
                contentAlignment = Alignment.Center
            ) {
                Box(
                    Modifier.heightIn(min = 32.dp)
                        .background(look.text, RoundedCornerShape(10.dp))
                        .padding(horizontal = 14.dp),
                    contentAlignment = Alignment.Center
                ) {
                    Text("Update", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink)
                }
            }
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
        Modifier.pick(active, look).press(action = action)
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
