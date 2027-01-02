package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

private object Edge {
    val icon = 7.dp
    val face = 18.dp
    val markGap = 8.dp
    val words = 33.dp
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
@Composable
fun Sidebar(
    gateway: Gateway,
    acts: Acts,
    trail: Trail,
    showsPages: Boolean = false,
    showPages: () -> Unit = {},
    hide: (() -> Unit)? = null
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    var looking by remember { mutableStateOf(gateway.shot == "jump") }
    var showsReachability by remember { mutableStateOf(gateway.shot == "reachability") }
    var renamingArtifact by remember { mutableStateOf<Pair<String, String>?>(null) }
    var editingArtifact by remember { mutableStateOf<ArtifactSettingsTarget?>(null) }
    fun filled(words: String) = TextFieldValue(words, TextRange(words.length))
    var field by remember { mutableStateOf(filled(if (looking) gateway.typed.orEmpty() else "")) }
    val query = field.text
    val typed = query.trim()
    val heard = gateway.found?.takeIf { typed.isNotEmpty() }
    val groups = heard?.groups.orEmpty()
    val pages = gateway.view.pages
    val threadSections = gateway.view.sections
    val listState = rememberLazyListState()
    val drag = rememberRowDrag(gateway, listState, LocalHapticFeedback.current)
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { drag.cancel() }
    var refreshing by remember { mutableStateOf(false) }
    val barHeight = TalkSize.besideOthers.height
    val requester = remember { FocusRequester() }

    val visibleFoundWorking by remember(groups) {
        derivedStateOf {
            val visibleKeys = listState.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }.toSet()
            val ordered = mutableListOf<String>()
            for (group in groups) {
                group.found.forEachIndexed { idx, item ->
                    val key = "found:${group.name}:$idx"
                    if ((item.mark as? FoundMark.State)?.isWorking == true &&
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
        field = TextFieldValue()
    }
    fun go(place: Place) {
        stop()
        gateway.ask("chose", "thread" to (place as? Place.Thread)?.id)
        trail.go(place)
    }
    fun run(action: ArtifactMenuAction, artifact: String, name: String, icon: String?) {
        val command = action.command()
        when {
            command != null -> gateway.artifact.send(artifact, command)
            action == ArtifactMenuAction.Open -> go(Place.Artifact(artifact, name))
            action == ArtifactMenuAction.Rename -> renamingArtifact = artifact to name
            action == ArtifactMenuAction.Settings -> editingArtifact = ArtifactSettingsTarget(artifact, name, icon)
        }
    }
    fun found(item: FoundItem) {
        val place = item.place
        if (place == FoundPlace.NewSpace) {
            stop()
            gateway.openSpaceForm()
            return
        }
        if (place is FoundPlace.Project) {
            gateway.lastProject = place.id
            gateway.ask("compose", "project" to place.id)
        }
        Place.found(place)?.let(::go)
        if (place is FoundPlace.Thread) item.message?.let { gateway.jumpTo(place.id, it) }
    }
    LaunchedEffect(typed, gateway.standing) {
        if (typed.isBlank()) {
            gateway.found = null
            gateway.ask("jump", "typed" to "")
        } else {
            delay(120)
            gateway.ask("jump", "typed" to typed)
        }
    }
    LaunchedEffect(gateway.jumpsTo) {
        field = filled(gateway.jumpsTo ?: return@LaunchedEffect)
        gateway.jumpsTo = null
        looking = true
        requester.requestFocus()
    }
    BackHandler(looking) { stop() }
    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.fillMaxWidth().height(Size.bar.grown).padding(start = Edge.icon),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Icon(if (gateway.hasConnectionBox) Icons.mehAsleep else Icons.meh, Edge.face, look.text)
            Spacer(Modifier.width(Edge.words - Edge.icon - Edge.face))
            Text("meh", Modifier.semantics { heading() }, color = look.text, style = Type.name)
            Box(Modifier.weight(1f).padding(start = 10.dp)) {
                gateway.syncNote?.takeIf { it.isUpdating }?.let { SyncNoteLabel(it) }
            }
            Row(Modifier.offset(x = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                if (gateway.view.pageGroups.isNotEmpty()) {
                    val unread = gateway.view.unpinnedPagesUnread
                    val pagesLabel = when (unread) {
                        UnreadTone.Bad, UnreadTone.Warn -> "Pages, needs you"
                        null -> "Pages"
                        UnreadTone.Good, UnreadTone.News -> "Pages, new"
                    }
                    val onUnpinnedPage = (trail.place as? Place.Page)?.of?.let {
                        gateway.pageFor(it)?.isPinned == false
                    } == true
                    IconButton(
                        icon = "layout-grid",
                        name = pagesLabel,
                        isOn = showsPages || onUnpinnedPage,
                        unreadTone = unread,
                        cutout = look.rail
                    ) {
                        stop()
                        showPages()
                    }
                }
                IconButton(Icons.settings, "Settings", trail.place is Place.Settings) { go(Place.Settings()) }
                if (hide != null) IconButton("panel-left", "Hide the sidebar", action = hide)
            }
        }
        if (gateway.hasConnectionBox) {
            ConnectionBox(gateway) { showsReachability = true }
            Spacer(Modifier.height(4.dp))
        }
        PullToRefreshBox(
            isRefreshing = refreshing,
            onRefresh = {
                refreshing = true
                gateway.scope.launch {
                    try {
                        gateway.refresh()
                    } finally {
                        refreshing = false
                    }
                }
            },
            modifier = Modifier.fillMaxWidth().weight(1f)
        ) {
            LazyColumn(
                Modifier.fillMaxSize().onPlaced { drag.listCoordinates = it },
                state = listState,
                contentPadding = PaddingValues(bottom = Edge.icon)
            ) {
                if (typed.isEmpty()) {
                    val pinnedArtifacts = gateway.view.pinnedArtifacts
                    if (pages.isNotEmpty() || pinnedArtifacts.isNotEmpty()) {
                        item(key = "pages-top") { Spacer(Modifier.height(4.dp)) }
                        items(pages, key = { "page:" + it.id }) { page ->
                            val target = Place.of(page)
                            PageRow(gateway, page, trail.place == target) { go(target) }
                        }
                        items(pinnedArtifacts, key = { "artifact:" + it.id }) { item ->
                            val id = item.id
                            val name = item.name
                            val target = Place.Artifact(id, name)
                            val active = (trail.place as? Place.Artifact)?.id == id
                            var menuOpen by remember(id) { mutableStateOf(false) }
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = Size.thread.grown)
                                    .padding(top = Size.betweenThreads)
                                    .pick(active, look, Rounded.control)
                                    .press { go(target) }
                                    .padding(start = Edge.icon, end = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(10.dp)
                            ) {
                                Box(Modifier.size(Size.projectTile), contentAlignment = Alignment.Center) {
                                    Icon(item.icon, Size.markColumn, if (active) look.text else look.quiet)
                                }
                                Text(
                                    name,
                                    Modifier.weight(1f),
                                    color = if (active) look.text else look.thread,
                                    style = Type.threadTitle,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Box {
                                    IconButton("ellipsis", "More for $name") { menuOpen = true }
                                    ArtifactMenu(item.menu, menuOpen, { menuOpen = false }) { run(it, id, name, item.icon) }
                                }
                            }
                        }
                    }
                    val selectedThread = (trail.place as? Place.Thread)?.id?.let {
                        gateway.info(it)?.top ?: it
                    }
                    threadSections.forEachIndexed { index, section ->
                        val sid = section.id
                        if (index > 0 || pages.isNotEmpty() || pinnedArtifacts.isNotEmpty()) {
                            item(key = "gap:$sid") { Spacer(Modifier.height(Size.aboveSection)) }
                        }
                        item(key = "head:$sid") {
                            val folded = section.isFolded
                            SectionToggle(section.name, folded, section.hides) {
                                if (sid == "other") gateway.chooseOtherThreadsOpen(folded)
                                else gateway.foldSection(sid, !folded)
                            }
                        }
                        items(drag.rowsOf(section), key = { it.id }) { row ->
                            val isDragged = drag.row == row.id
                            val inList = when {
                                isDragged -> Modifier.zIndex(1f).followsFinger(drag)
                                    .graphicsLayer { alpha = if (drag.over == null) 1f else 0f }
                                    .background(look.raise3, RoundedCornerShape(Rounded.control))
                                drag.over == row.id -> Modifier.background(look.raise3, RoundedCornerShape(Rounded.control))
                                drag.row == null || LocalStill.current -> Modifier
                                else -> Modifier.animateItem(null, tween(Motion.usual, easing = Motion.curve), null)
                            }
                            val thread = row.thread
                            val place = Place.Thread(thread)
                            val isRowOpen = selectedThread == thread
                            val hasArtifacts = row.totalArtifacts > 0
                            val isExpanded = row.showsArtifacts
                            Column(inList.fillMaxWidth()) {
                                Row(
                                    Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Box(Modifier.weight(1f)) {
                                        ThreadRow(
                                            gateway, acts, row, sid, drag, isRowOpen
                                        ) { go(place) }
                                    }
                                    if (hasArtifacts) {
                                        IconButton(
                                            if (isExpanded) "chevron-down" else "chevron-right",
                                            "${if (isExpanded) "Collapse" else "Expand"} ${row.title} artifacts"
                                        ) {
                                            gateway.ask("toggle_thread_artifacts", "thread" to thread)
                                        }
                                    }
                                }
                                if (isExpanded) {
                                    Column(
                                        Modifier
                                            .fillMaxWidth()
                                            .padding(start = 17.dp, top = 2.dp, bottom = 2.dp)
                                            .drawBehind {
                                                drawLine(
                                                    color = look.line,
                                                    start = androidx.compose.ui.geometry.Offset(0f, 0f),
                                                    end = androidx.compose.ui.geometry.Offset(0f, size.height),
                                                    strokeWidth = 1.dp.toPx()
                                                )
                                            }
                                            .padding(start = 10.dp),
                                        verticalArrangement = Arrangement.spacedBy(1.dp)
                                    ) {
                                        for (art in row.artifacts) {
                                            val artId = art.id
                                            val artName = art.name
                                            val isArtOpen = (trail.place as? Place.Artifact)?.id == artId
                                            var artMenuOpen by remember(artId) { mutableStateOf(false) }
                                            Row(
                                                Modifier
                                                    .fillMaxWidth()
                                                    .heightIn(min = 44.dp)
                                                    .pick(isArtOpen, look, Rounded.control)
                                                    .press { go(Place.Artifact(artId, artName)) }
                                                    .padding(start = 8.dp, end = 2.dp),
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                                            ) {
                                                Icon(art.icon, size = 14.dp, color = if (isArtOpen) look.text else look.quiet)
                                                Text(
                                                    artName,
                                                    Modifier.weight(1f),
                                                    style = Type.control,
                                                    color = if (isArtOpen) look.text else look.quiet,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis
                                                )
                                                if (art.hasErrors) {
                                                    Box(Modifier.size(6.dp).clip(CircleShape).background(look.failed))
                                                }
                                                Box {
                                                    IconButton("ellipsis", "More for $artName") { artMenuOpen = true }
                                                    ArtifactMenu(art.menu, artMenuOpen, { artMenuOpen = false }) {
                                                        run(it, artId, artName, art.icon)
                                                    }
                                                }
                                            }
                                        }
                                        row.artifactOverflow?.let { overflow ->
                                            val label = when (overflow) {
                                                is ArtifactOverflowAction.ShowMore -> "Show ${overflow.count} more"
                                                ArtifactOverflowAction.ShowLess -> "Show less"
                                                is ArtifactOverflowAction.ShowAll -> "All ${overflow.total}…"
                                            }
                                            Row(
                                                Modifier
                                                    .fillMaxWidth()
                                                    .heightIn(min = 44.dp)
                                                    .press {
                                                        when (overflow) {
                                                            is ArtifactOverflowAction.ShowMore,
                                                            ArtifactOverflowAction.ShowLess ->
                                                                gateway.ask("toggle_thread_artifacts_all", "thread" to thread)
                                                            is ArtifactOverflowAction.ShowAll ->
                                                                gateway.ask("open_thread_artifacts", "thread" to thread)
                                                        }
                                                    }
                                                    .padding(horizontal = 8.dp),
                                                verticalAlignment = Alignment.CenterVertically
                                            ) {
                                                Text(label, style = Type.note, color = look.faint)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if (threadSections.isEmpty() && pages.isEmpty() && pinnedArtifacts.isEmpty()) item(key = "empty") {
                        val line = when {
                            gateway.state.bool("synced") -> "No threads yet."
                            gateway.standing == Standing.Connecting -> "Loading threads…"
                            else -> "Threads will show up once ${gateway.name.ifEmpty { "your gateway" }} is back."
                        }
                        Text(line, Modifier.padding(Edge.icon), style = Type.threadTitle, color = look.quiet)
                    }
                } else {
                    groups.forEachIndexed { index, group ->
                        val name = group.name
                        if (index > 0) {
                            item(key = "fgap:$name") { Spacer(Modifier.height(Size.aboveProject)) }
                        }
                        stickyHeader(key = "fhead:$name") { SectionHeading(name) }
                        val items = group.found
                        items(items.size, key = { idx -> "found:$name:$idx" }) { idx ->
                            val row = items[idx]
                            val key = "found:$name:$idx"
                            val turnIndex = visibleFoundWorking.indexOf(key).coerceAtLeast(0)
                            val turnCount = visibleFoundWorking.size.coerceAtLeast(1)
                            Result(row, turnIndex, turnCount) { found(row) }
                        }
                    }
                    heard?.empty?.let { empty ->
                        item(key = "no-matches") {
                            Text(empty, Modifier.padding(Edge.icon), style = Type.threadTitle, color = look.quiet)
                        }
                    }
                    heard?.note?.let { note ->
                        item(key = "found-note") {
                            Text(note, Modifier.padding(Edge.icon), style = Type.note, color = look.quiet)
                        }
                    }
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
                    .background(look.pop, CircleShape).outlined(CircleShape)
                    .padding(start = 14.dp, end = if (showClear) 2.dp else 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon("search", Size.iconAlone)
                BasicTextField(
                    field,
                    { field = it },
                    Modifier.weight(1f)
                        .focusRequester(requester)
                        .onFocusChanged { state ->
                            if (state.isFocused) looking = true
                            else if (field.text.isEmpty()) looking = false
                        }
                        .semantics { contentDescription = "Jump to anything" },
                    singleLine = true,
                    textStyle = Type.threadTitle.copy(color = look.text),
                    cursorBrush = SolidColor(look.text),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { groups.firstOrNull()?.found?.firstOrNull()?.let(::found) })
                ) { drawField ->
                    if (query.isEmpty()) Text("Jump to anything", color = look.quiet, style = Type.threadTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    drawField()
                }
                if (showClear) IconButton("x", "Close search", action = ::stop)
            }
            if (!looking) {
                BellCircle(gateway, trail.place == Place.Notifications, barHeight) {
                    go(Place.Notifications)
                }
                if (gateway.canOperate) {
                    var newMenu by remember { mutableStateOf(false) }
                    val openMenu = { newMenu = true }
                    Box {
                        Box(
                            Modifier.size(barHeight).clip(CircleShape)
                                .press(longPress = openMenu.takeIf { gateway.canCreateSpace }) { go(Place.New) }
                                .background(look.main, CircleShape)
                                .semantics {
                                    contentDescription = "New thread"
                                    if (trail.place == Place.New) selected = true
                                },
                            contentAlignment = Alignment.Center
                        ) {
                            Icon("new-thread", Size.iconAlone, look.ink)
                        }
                        Menu(newMenu && gateway.canCreateSpace, { newMenu = false }, 200.dp) {
                            MenuChoice("New thread", icon = { Icon("new-thread", 16.dp) }) {
                                newMenu = false
                                go(Place.New)
                            }
                            MenuChoice("New space", icon = { Icon(Icons.space, 16.dp) }) {
                                newMenu = false
                                stop()
                                gateway.openSpaceForm()
                            }
                        }
                    }
                }
            }
        }
        if (showsReachability) ReachabilitySheet(gateway) { showsReachability = false }
        renamingArtifact?.let { (id, name) ->
            RenameArtifactDialog(
                initial = name,
                dismiss = { renamingArtifact = null },
                rename = { next -> gateway.artifact.rename(id, next) }
            )
        }
        editingArtifact?.let { target ->
            ArtifactSettingsSheet(
                gateway = gateway,
                initialName = target.name,
                initialIcon = target.icon,
                dismiss = { editingArtifact = null },
                onSave = { nextName, iconChanged, nextIcon ->
                    gateway.artifact.update(target.id, nextName, iconChanged, nextIcon)
                }
            )
        }
        gateway.threadArtifacts?.let { sheet ->
            val closeSheet = {
                gateway.threadArtifacts = null
                gateway.ask("close_thread_artifacts")
            }
            ArtifactsSheet(
                sheet = sheet,
                choose = { chosen ->
                    closeSheet()
                    go(chosen)
                },
                onAction = { action, item ->
                    if (action == ArtifactMenuAction.Open) closeSheet()
                    run(action, item.id, item.name, item.icon)
                },
                dismiss = closeSheet
            )
        }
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

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun PageRow(gateway: Gateway, page: SidebarPage, active: Boolean, action: () -> Unit) {
    val look = LocalLook.current
    val unread = page.unread
    val ground = if (active) look.pick else look.rail
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.fillMaxWidth().heightIn(min = Size.thread.grown)
                .padding(top = Size.betweenThreads)
                .pick(active, look, Rounded.control)
                .press(longPress = { menu = true }, action = action)
                .padding(horizontal = Edge.icon),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Box(Modifier.size(Size.projectTile), contentAlignment = Alignment.Center) {
                Box(Modifier.size(Size.markColumn), contentAlignment = Alignment.Center) {
                    Icon(page.icon, Size.markColumn, if (active) look.text else look.quiet)
                    if (unread != null) {
                        Box(
                            Modifier.align(Alignment.TopEnd)
                                .offset(x = 2.dp, y = (-2).dp)
                                .size(9.dp)
                                .background(ground, CircleShape),
                            contentAlignment = Alignment.Center
                        ) {
                            Box(Modifier.size(6.dp).background(look.pageUnread(unread), CircleShape))
                        }
                    }
                }
            }
            Text(
                page.name,
                Modifier.weight(1f),
                style = Type.threadTitle,
                color = if (active) look.text else look.thread,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
        Menu(menu, { menu = false }) {
            MenuChoice("Unpin", icon = { Icon("pin-off") }) {
                menu = false
                gateway.pinPage(page.extensionId, page.page, false)
            }
        }
    }
}

@Composable
private fun BellCircle(gateway: Gateway, active: Boolean, size: Dp, action: () -> Unit) {
    val look = LocalLook.current
    val fill = if (active) look.popChosen else look.pop
    val news = gateway.state.str("news")
    val updating = gateway.state.str("updating")
    val label = when (news) {
        "" -> if (updating.isEmpty()) "Inbox" else "Inbox, updating"
        "needs_you" -> "Inbox, needs you"
        else -> "Inbox, new"
    }
    Box(
        Modifier.size(size).clip(CircleShape)
            .background(fill, CircleShape).outlined(CircleShape)
            .press(action = action)
            .semantics {
                contentDescription = label
                if (active) selected = true
            },
        contentAlignment = Alignment.Center
    ) {
        Icon(Icons.notifications, Size.iconAlone, if (active) look.text else look.quiet)
        if (news.isNotEmpty()) {
            Box(
                Modifier.offset(x = 8.dp, y = (-8).dp).size(11.dp).background(fill, CircleShape),
                contentAlignment = Alignment.Center
            ) { StateMark(rowState(news)) }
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
private fun SectionToggle(name: String, folded: Boolean, hides: HiddenRows?, action: () -> Unit) {
    val look = LocalLook.current
    val does = "${if (folded) "Expand" else "Collapse"} $name"
    val says = listOf(does, hides?.says.orEmpty()).filter { it.isNotEmpty() }.joinToString(", ")
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.thread.grown)
            .press(action = action)
            .padding(horizontal = Edge.icon)
            .semantics { contentDescription = says },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Text(
            name,
            color = look.quiet,
            style = Type.label.copy(fontWeight = FontWeight.Medium),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        Icon(if (folded) "chevron-right" else "chevron-down", 13.dp, look.faint)
        hides?.let { StateMark(it.state) }
    }
}

@Composable
private fun ProjectTile(
    icon: ProjectIcon?,
    state: RowState,
    working: Boolean,
    cutout: Color
) {
    val look = LocalLook.current
    Box(Modifier.size(Size.projectTile)) {
        ProjectIconView(icon, Size.projectTile)
        if (state != RowState.Quiet) {
            val isRing = state == RowState.Working || state == RowState.Later
            val badgeSize = if (isRing) 14.dp else 13.dp
            val offset = if (isRing) 3.5.dp else 3.dp
            Box(
                Modifier
                    .align(Alignment.BottomEnd)
                    .offset(x = offset, y = offset)
                    .size(badgeSize)
                    .background(cutout, CircleShape),
                contentAlignment = Alignment.Center
            ) {
                when (state) {
                    RowState.Working -> CornerSpinner(working, 9.5.dp)
                    RowState.Later -> Spacer(
                        Modifier
                            .size(9.dp)
                            .graphicsLayer { alpha = 0.85f }
                            .drawBehind {
                                val strokePx = 1.5.dp.toPx()
                                drawCircle(
                                    color = look.quiet,
                                    radius = (size.minDimension - strokePx) / 2f,
                                    style = Stroke(
                                        width = strokePx,
                                        pathEffect = PathEffect.dashPathEffect(
                                            floatArrayOf(2.dp.toPx(), 2.dp.toPx())
                                        )
                                    )
                                )
                            }
                    )
                    else -> Box(Modifier.graphicsLayer { scaleX = 0.85f; scaleY = 0.85f }) {
                        StateMark(state, working, boxSize = 10.dp)
                    }
                }
            }
        }
    }
}

@Composable
private fun ThreadRow(
    gateway: Gateway,
    acts: Acts,
    row: SidebarRow,
    section: String,
    drag: RowDrag,
    isOpen: Boolean,
    choose: () -> Unit
) {
    val look = LocalLook.current
    val isDragged = drag.row == row.id
    val isRaised = isDragged || drag.over == row.id
    val active = isOpen && !isRaised
    val bold = row.isForYou
    val state = row.state
    val asks = if (state == RowState.NeedsYou) row.asks.orEmpty() else ""
    val isTwoLine = asks.isNotEmpty()
    val height = if (isTwoLine) Size.needsYouThread else Size.thread
    val detail = row.detail
    val pr = row.pr
    var menu by remember { mutableStateOf(false) }
    val openMenu = { menu = true }
    val moves = row.moves
    val holdDrag = object : HoldDrag {
        override fun onStart(at: Offset) {
            menu = false
            drag.begin(row.id, section, at)
        }

        override fun onMove(to: Offset) {
            if (drag.row == row.id) drag.move(to)
        }

        override fun onEnd(isDropped: Boolean) {
            menu = false
            if (drag.row != row.id) return
            if (isDropped) drag.drop() else drag.cancel()
        }
    }

    Box(Modifier.padding(top = Size.betweenThreads)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = height.grown)
                .pick(active, look, Rounded.control)
                .press(
                    longPress = openMenu.takeIf { hasThreadMenu(gateway, acts, row.thread) },
                    drag = holdDrag.takeIf { canDrag(row) },
                    fades = !isDragged,
                    action = choose
                )
                .clearAndSetSemantics {
                    contentDescription = row.aloud
                    customActions = moves.map { move ->
                        CustomAccessibilityAction(move.words) {
                            gateway.ask("move_in_sidebar", "thread" to row.thread, "direction" to move.direction.sentAs())
                            true
                        }
                    }
                }
                .padding(horizontal = Edge.icon)
                .padding(vertical = if (isTwoLine) 9.dp else 0.dp),
            verticalAlignment = if (isTwoLine) Alignment.Top else Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Box(Modifier.padding(top = if (isTwoLine) 2.dp else 0.dp)) {
                val cutout = if (isRaised) look.raise3 else if (active) look.pick else look.rail
                ProjectTile(row.projectIcon, state, row.isWorking, cutout)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        row.title,
                        Modifier.weight(1f),
                        color = if (active || bold) look.text else look.thread,
                        style = if (bold) Type.threadTitle.copy(fontWeight = FontWeight.SemiBold) else Type.threadTitle,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    if (pr != null || detail.isNotEmpty()) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            pr?.let { PullRequestIcon(it.icon, it.tone) }
                            Beside(detail, Modifier)
                        }
                    }
                }
                if (isTwoLine) {
                    Text(
                        asks,
                        color = look.quiet,
                        style = Type.label,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
        ThreadMenu(gateway, acts, row.thread, menu) { menu = false }
    }
}

@Composable
private fun Beside(words: String, modifier: Modifier = Modifier.widthIn(max = 96.dp)) {
    if (words.isNotEmpty()) Text(
        words,
        modifier,
        color = LocalLook.current.faint,
        style = Type.label.copy(fontFeatureSettings = "tnum"),
        maxLines = 1,
        overflow = TextOverflow.Ellipsis
    )
}

@Composable
private fun Result(item: FoundItem, turnIndex: Int, turnCount: Int, choose: () -> Unit) {
    val look = LocalLook.current
    val said = item.message
    val height = if (said == null) Size.thread else Size.needsYouThread
    Row(
        Modifier.fillMaxWidth().heightIn(min = height.grown).press(action = choose)
            .padding(horizontal = Edge.icon, vertical = if (said == null) 0.dp else 9.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Edge.markGap)
    ) {
        when (val mark = item.mark) {
            is FoundMark.Project -> Box(Modifier.width(Size.markColumn), contentAlignment = Alignment.Center) {
                ProjectIconView(mark.icon, 18.dp)
            }
            is FoundMark.Icon -> Box(Modifier.width(Size.markColumn), contentAlignment = Alignment.Center) {
                Icon(mark.name)
            }
            is FoundMark.State -> StateMark(mark.state, mark.isWorking, turnIndex, turnCount, Size.markColumn)
        }
        val title = @Composable { modifier: Modifier ->
            Text(item.title, modifier, color = if (item.isArchived) look.quiet else look.text,
                style = Type.threadTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (LocalDensity.current.isLargeText) Column(Modifier.padding(vertical = 5.dp)) {
                title(Modifier)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Beside(item.detail, Modifier.weight(1f, fill = false))
                    Beside(item.age.orEmpty(), Modifier)
                }
            } else Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(Edge.markGap)
            ) {
                title(Modifier.weight(1f))
                Beside(item.detail)
                Beside(item.age.orEmpty(), Modifier)
            }
            said?.let { FoundLine(it) }
        }
    }
}

@Composable
private fun FoundLine(said: FoundMessage) {
    val look = LocalLook.current
    val isCode = said.icon != null
    val line = buildAnnotatedString {
        for (part in said.parts) {
            if (part.isFound) {
                withStyle(SpanStyle(color = look.text, fontWeight = FontWeight.Medium)) { append(part.text) }
            } else {
                append(part.text)
            }
        }
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        if (said.icon != null) Icon(said.icon, 12.dp)
        Text(
            line,
            color = look.quiet,
            style = if (isCode) Type.mono(Size.note) else Type.note,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun ConnectionBox(gateway: Gateway, action: () -> Unit) {
    val look = LocalLook.current
    val context = LocalContext.current
    val isNoInternet = gateway.standing is Standing.Offline && !gateway.isNetworkSatisfied
    val isTooOld = gateway.standing is Standing.TooOld
    val iconName = if (isTooOld) Icons.updateAvailable else Icons.offline
    val iconColor = if (isTooOld) look.needsYou else look.failed
    val words = if (isNoInternet) "No internet" else gateway.trouble.orEmpty()
    val unsent = if (!isTooOld && gateway.outboxWaiting > 0) "${gateway.outboxWaiting} unsent" else null
    val description = if (unsent != null) "$words, $unsent" else words

    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row.grown)
            .outlined(RoundedCornerShape(Rounded.card)),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = Size.row.grown)
                .press(action = action)
                .clearAndSetSemantics { contentDescription = description },
            verticalAlignment = Alignment.CenterVertically
        ) {
            Box(
                Modifier.padding(start = Edge.icon, end = 10.dp).width(Size.projectTile),
                contentAlignment = Alignment.Center
            ) {
                if (gateway.isUpdating && !isNoInternet) Spinner(Size.markColumn) else Icon(iconName, Size.markColumn, iconColor)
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
                    style = Type.label.copy(fontFeatureSettings = "tnum"),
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
                        .background(look.main, RoundedCornerShape(Rounded.control))
                        .padding(horizontal = 14.dp),
                    contentAlignment = Alignment.Center
                ) {
                    Text("Update", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink)
                }
            }
        }
    }
}
