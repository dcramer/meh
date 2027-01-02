package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private const val MOST_ARTIFACTS = 4

fun JSONObject.asPanel(): JSONObject? {
    val opens = obj("opens") ?: return null
    val screen = opens.obj("screen")
    return when {
        screen != null -> json("panel" to "screen", "screen" to json(
            "by" to screen.str("by"), "id" to screen.str("id"), "title" to str("name")
        ))
        opens.has("thing") -> json("thing" to opens.str("thing"), "title" to str("name"), "about" to str("about"))
        else -> null
    }
}

private fun open(gateway: Gateway, thread: String, trail: Trail, row: JSONObject) {
    val opens = row.obj("opens")
    val url = opens?.str("url").orEmpty()
    val file = opens?.str("file").orEmpty()
    when {
        url.isNotEmpty() -> gateway.ask("open_page", "thread" to thread, "url" to url)
        file.isNotEmpty() -> gateway.ask("open_file", "thread" to thread, "path" to file)
        else -> row.asPanel()?.let(trail::opens)
    }
}

@Composable
fun OverviewPage(gateway: Gateway, thread: String, trail: Trail, header: AroundPanel) {
    LaunchedEffect(thread) { gateway.ask("list", "thread" to thread) }
    DisposableEffect(thread) {
        gateway.panelReady = false
        onDispose {
            gateway.panelReady = false
            gateway.ask("list_away")
        }
    }
    val listed = gateway.overview(thread)
    val context = listed?.obj("context")
    val space = listed?.obj("space")
    val documents = space?.rows("documents").orEmpty()
    val newThread = space?.str("new_thread").orEmpty().takeIf { gateway.canOperate }.orEmpty()
    val focus = LocalFocusManager.current
    val subthreads = listed?.obj("subthreads")
    val subRows = subthreads?.rows("rows").orEmpty()
    val allSubs = subthreads?.str("all").orEmpty()
    val workingSubs = remember(subRows) {
        subRows.filter { it.str("state") == "working" && it.bool("working") }.map { it.str("thread") }
    }
    val panels = listed?.rows("panels").orEmpty()
    val shownThings = listed?.rows("live").orEmpty() + listed?.rows("things").orEmpty()
    val artifacts = listed?.rows("artifacts").orEmpty()
    val all = listed?.str("all").orEmpty()
    val says = listed?.str("says").orEmpty()
    val hasRows = space != null || subthreads != null || context != null ||
        panels.isNotEmpty() || shownThings.isNotEmpty() || artifacts.isNotEmpty()
    if (hasRows || says.isNotEmpty()) SideEffect { gateway.panelReady = true }
    Column(Modifier.fillMaxSize()) {
        PanelHeader(header, "Overview")
        OverviewList(trail.listAt, says, listed?.bool("is_loading") == true) {
            if (subthreads != null) section("subthreads", "Subthreads", subthreads.optInt("total")) {
                rows("subthread", subRows, "thread") { row ->
                    val id = row.str("thread")
                    SubthreadPanelRow(row, workingSubs.indexOf(id).coerceAtLeast(0), workingSubs.size.coerceAtLeast(1)) {
                        focus.clearFocus()
                        trail.opensFromPanel(id)
                    }
                }
                if (allSubs.isNotEmpty()) row("all:subthreads") {
                    OverviewRow("list", allSubs, isQuiet = true, press = trail::listsSubthreads)
                }
            }
            artifacts(artifacts, trail, MOST_ARTIFACTS)
            if (panels.isNotEmpty()) section("tools", "Tools") {
                rows("panel", panels, "panel") { panel ->
                    OverviewRow(
                        panel.str("icon"), panel.str("name"), panel.str("about"), panel.str("says"),
                        panel.counts(), hasFailed = panel.bool("failed")
                    ) {
                        focus.clearFocus()
                        trail.opens(panel)
                    }
                }
            }
            if (documents.isNotEmpty() || newThread.isNotEmpty()) section("space", "Space") {
                rows("document", documents, "panel") { document ->
                    SpaceDocumentRow(gateway, document) {
                        focus.clearFocus()
                        trail.opens(document)
                    }
                }
                if (newThread.isNotEmpty()) row("new-thread") {
                    NewThreadRow(
                        newThread,
                        space?.rows("projects").orEmpty(),
                        space?.bool("search_projects") == true
                    ) { project ->
                        focus.clearFocus()
                        gateway.composeProject(project)
                        gateway.ask("chose", "thread" to null)
                        trail.go(Place.New)
                    }
                }
            }
            if (shownThings.isNotEmpty() || all.isNotEmpty()) section("from", listed?.str("from").orEmpty()) {
                rows("thing", shownThings, "id") { ThingRow(it) { open(gateway, thread, trail, it) } }
                if (all.isNotEmpty()) row("all:things") {
                    OverviewRow("list", all, isNew = listed?.bool("all_has_news") == true, isQuiet = true, press = trail::listsAll)
                }
            }
            if (context != null) section("context", heading = null) { row("context") { ContextRow(context) } }
            if (space != null) section("about", "About this Space") {
                rows("fact", space.rows("facts"), "name") { SpaceFactRow(it.str("name"), it.str("says")) }
                row("about:note") {
                    Text(
                        space.str("note"), Modifier.fillMaxWidth().padding(OverviewLayout.inset),
                        style = Type.label, color = LocalLook.current.quiet
                    )
                }
            }
        }
    }
}

private fun OverviewSections.artifacts(all: List<JSONObject>, trail: Trail, most: Int = Int.MAX_VALUE) {
    if (all.isEmpty()) return
    val archived = all.count { it.bool("archived") }
    val showsArchived = trail.panel?.showsArchived == true
    val listed = if (showsArchived) all else all.filter { !it.bool("archived") }
    val heading: @Composable (Modifier) -> Unit = { modifier ->
        if (archived == 0) OverviewHeading("Artifacts", listed.size, modifier.padding(bottom = OverviewLayout.underHeading))
        else ArtifactsHeading(listed.size, archived, showsArchived, modifier, trail::togglesArchived)
    }
    section("artifacts", heading, if (archived == 0) 0.dp else OverviewLayout.top) {
        rows("artifact", listed.take(most), "id") {
            ArtifactRow(it) { trail.opens(json("artifact" to it.str("id"), "name" to it.str("name"))) }
        }
        if (listed.size > most) row("all:artifacts") {
            OverviewRow("list", "All ${listed.size}", isQuiet = true, press = trail::listsArtifacts)
        }
    }
}

@Composable
fun AllArtifactsPage(gateway: Gateway, thread: String, trail: Trail, header: AroundPanel) {
    LaunchedEffect(thread) { gateway.ask("list", "thread" to thread) }
    DisposableEffect(thread) {
        gateway.panelReady = false
        onDispose {
            gateway.panelReady = false
            gateway.ask("list_away")
        }
    }
    val artifacts = gateway.overview(thread)?.rows("artifacts").orEmpty()
    if (artifacts.isNotEmpty()) SideEffect { gateway.panelReady = true }
    Column(Modifier.fillMaxSize()) {
        PanelHeader(header, "Artifacts")
        OverviewList(trail.allAt, "", false) { artifacts(artifacts, trail) }
    }
}

@Composable
private fun SpaceDocumentRow(gateway: Gateway, document: JSONObject, press: () -> Unit) {
    val look = LocalLook.current
    val blocks = document.optJSONArray("blocks")?.takeIf { it.length() > 0 }
    val message = document.str("message")
    val note = document.str("note")
    val most = if (LocalDensity.current.isLargeText) Int.MAX_VALUE else 2
    Column(
        Modifier.fillMaxWidth()
            .heightIn(min = OverviewLayout.row)
            .press(action = press)
            .semantics(mergeDescendants = true) {}
            .padding(horizontal = OverviewLayout.inset, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically)
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(OverviewLayout.iconGap)
        ) {
            Box(Modifier.width(Size.markColumn), contentAlignment = Alignment.Center) {
                Icon(document.str("icon"), Size.icon, look.quiet)
            }
            Text(
                document.str("name"), Modifier.weight(1f),
                style = Type.sans(Size.body, FontWeight.Medium), color = look.text
            )
            OverviewChevron()
        }
        if (blocks != null || message.isNotEmpty() || note.isNotEmpty()) Column(
            Modifier.fillMaxWidth().padding(start = Size.markColumn + OverviewLayout.iconGap),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            if (blocks != null) CompactMarkdownPreview(gateway, blocks, document.bool("truncated"))
            if (message.isNotEmpty()) {
                Text(message, style = Type.label, color = look.quiet, maxLines = most, overflow = TextOverflow.Ellipsis)
            }
            if (note.isNotEmpty()) {
                Text(note, style = Type.note, color = look.faint, maxLines = most, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

@Composable
private fun NewThreadRow(
    label: String,
    projects: List<JSONObject>,
    showsSearch: Boolean,
    open: (String) -> Unit
) {
    val only = projects.singleOrNull()
    if (only != null) return OverviewRow("plus", label) { open(only.str("id")) }
    var menuOpen by remember(showsSearch) { mutableStateOf(false) }
    var sheetOpen by remember(showsSearch) { mutableStateOf(false) }
    if (showsSearch) {
        OverviewRow("plus", label) { sheetOpen = true }
        if (sheetOpen) {
            PickerSheet(
                title = "New thread in",
                searchPlaceholder = "Search projects",
                items = projects.map {
                    PickerItem(
                        id = it.str("id"),
                        name = it.str("name"),
                        projectIcon = it.typedOrNull<ProjectIcon>("project_icon")
                    )
                },
                showsSearch = true,
                multiSelect = false,
                onSelect = open,
                done = { sheetOpen = false }
            )
        }
        return
    }
    Box(Modifier.fillMaxWidth()) {
        OverviewRow("plus", label) { menuOpen = true }
        Menu(menuOpen, { menuOpen = false }) {
            MenuChoices(projects) {
                menuOpen = false
                open(it.str("id"))
            }
        }
    }
}

@Composable
private fun ContextRow(context: JSONObject) {
    val look = LocalLook.current
    val says = context.str("says")
    val level = if (context.bool("is_high")) look.text else look.quiet
    Column(
        Modifier.fillMaxWidth()
            .padding(OverviewLayout.inset)
            .clearAndSetSemantics { contentDescription = "Context, $says" },
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        BesideOrBelow(
            spacing = 8.dp,
            first = { Text("Context", style = Type.control, color = look.text) },
            second = { Text(says, style = Type.figures, color = level) }
        )
        context.optDouble("share").takeIf { it.isFinite() }?.let {
            val share by animateFloatAsState(
                it.toFloat(), tween(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
            )
            HatchMeter(share, level, Modifier.height(6.dp))
        }
    }
}

@Composable
private fun SpaceFactRow(name: String, says: String) {
    val look = LocalLook.current
    val inset = Modifier.fillMaxWidth().padding(OverviewLayout.inset).semantics(mergeDescendants = true) {}
    if (LocalDensity.current.isLargeText) Column(inset, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(name, style = Type.reading, color = look.quiet)
        Text(says, style = Type.reading, color = look.text)
    } else Row(inset, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(name, Modifier.alignByBaseline(), style = Type.reading, color = look.quiet)
        Text(says, Modifier.weight(1f).alignByBaseline(), style = Type.reading, color = look.text, textAlign = TextAlign.End)
    }
}

@Composable
fun AllSubthreadsPage(gateway: Gateway, thread: String, trail: Trail, header: AroundPanel) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val typed = trail.panel?.typed.orEmpty()
    val words = typed.trim()
    LaunchedEffect(thread, words) {
        gateway.ask("list", "thread" to thread, "words" to words, "subthreads" to true)
    }
    DisposableEffect(thread) {
        gateway.panelReady = false
        onDispose {
            gateway.panelReady = false
            gateway.ask("list_away")
        }
    }
    var listed by remember { mutableStateOf<JSONObject?>(null) }
    val heard = gateway.subthreads(thread)
    if (heard != null && heard.str("words") == words) listed = heard
    val groups = listed?.rows("groups").orEmpty()
    val says = listed?.str("says").orEmpty()
    if (groups.isNotEmpty() || says.isNotEmpty()) SideEffect { gateway.panelReady = true }
    val list = trail.allAt
    val workingIds by remember(groups) {
        derivedStateOf {
            val visibleKeys = list.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }.toSet()
            val ordered = mutableListOf<String>()
            for (group in groups) {
                for (row in group.rows("rows")) {
                    val id = row.str("thread")
                    if (row.str("state") == "working" && row.bool("working") &&
                        visibleKeys.contains("subthread:$id") && !ordered.contains(id)
                    ) {
                        ordered.add(id)
                    }
                }
            }
            ordered
        }
    }
    val turnCount = workingIds.size.coerceAtLeast(1)
    LaunchedEffect(list.isScrollInProgress) { if (list.isScrollInProgress) focus.clearFocus() }
    Column(Modifier.fillMaxSize()) {
        PanelHeader(header, "Subthreads")
        SearchField(
            typed, listed?.str("search") ?: "Search subthreads",
            Modifier.inOverviewColumn(), hasIcon = true, change = trail::finds
        )
        OverviewList(list, says, false) {
            for (group in groups) section("group:" + group.str("name"), group.str("name"), group.optInt("count")) {
                rows("subthread", group.rows("rows"), "thread") { row ->
                    val id = row.str("thread")
                    SubthreadPanelRow(row, workingIds.indexOf(id).coerceAtLeast(0), turnCount) {
                        focus.clearFocus()
                        trail.opensFromPanel(id)
                    }
                }
            }
        }
    }
}

@Composable
fun AllThingsPage(gateway: Gateway, thread: String, trail: Trail, header: AroundPanel) {
    val focus = LocalFocusManager.current
    val typed = trail.panel?.typed.orEmpty()
    val words = typed.trim()
    val atLeast = trail.panel?.atLeast ?: 0
    LaunchedEffect(thread, words, atLeast) {
        gateway.ask("list", "thread" to thread, "words" to words, "at_least" to atLeast)
    }
    DisposableEffect(thread) {
        gateway.panelReady = false
        onDispose {
            gateway.panelReady = false
            gateway.ask("list_away")
        }
    }
    var listed by remember { mutableStateOf<JSONObject?>(null) }
    val heard = gateway.things(thread)
    if (heard != null && heard.str("words") == words) listed = heard
    val rows = listed?.rows("rows").orEmpty()
    val says = listed?.str("says").orEmpty()
    if (rows.isNotEmpty() || says.isNotEmpty()) SideEffect { gateway.panelReady = true }
    val list = trail.allAt
    LaunchedEffect(list.isScrollInProgress) { if (list.isScrollInProgress) focus.clearFocus() }
    val isNearTheEnd by remember(list) {
        derivedStateOf {
            val last = list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            listed?.let { last >= it.optInt("asks_from") } == true
        }
    }
    val more = listed?.optInt("at_least") ?: 0
    LaunchedEffect(isNearTheEnd, more) { if (isNearTheEnd && more > 0) trail.wantsOlder(more) }
    Column(Modifier.fillMaxSize()) {
        PanelHeader(header, listed?.str("from") ?: gateway.overview(thread)?.str("from").orEmpty())
        SearchField(
            typed, listed?.str("search") ?: "Search",
            Modifier.inOverviewColumn(), hasIcon = true, change = trail::finds
        )
        OverviewList(list, says, listed?.bool("is_loading") == true) {
            if (rows.isNotEmpty()) section("things", heading = null) {
                rows("thing", rows, "id") {
                    ThingRow(it) {
                        focus.clearFocus()
                        open(gateway, thread, trail, it)
                    }
                }
            }
        }
    }
}

@Composable
fun ThingPage(gateway: Gateway, thread: String, one: JSONObject, header: AroundPanel) {
    val which = one.str("thing")
    val open = { gateway.ask("open_thing", "thread" to thread, "thing" to which) }
    DisposableEffect(thread, which) {
        gateway.panelReady = false
        open()
        onDispose {
            gateway.panelReady = false
            gateway.ask("close_thing")
        }
    }
    val thing = gateway.thing(thread, which)
    val trouble = thing?.str("trouble").orEmpty()
    val save = { gateway.ask("save_thing", "thread" to thread, "thing" to which) }.takeIf { thing?.bool("saves") == true }
    Column(Modifier.fillMaxSize()) {
        PanelHeader(header, one.str("title"), one.str("about"), save)
        Box(Modifier.fillMaxSize()) {
            if (trouble.isEmpty()) PageView(gateway, which, one.str("title")) else PanelFailure(trouble, open)
            if (thing?.bool("is_loading") == true) PanelLoading()
        }
    }
}

@Composable
private fun ThingRow(row: JSONObject, press: () -> Unit) {
    OverviewRow(row.str("icon"), row.str("name"), row.str("about"), row.str("when"), isNew = row.bool("is_new"), press = press)
}

@Composable
internal fun SharesItsRoom(modifier: Modifier, atTheEnd: Boolean = false, nameAndAbout: @Composable () -> Unit) {
    Layout(nameAndAbout, modifier) { parts, limits ->
        val gap = 12.dp.roundToPx()
        val name = parts.first()
        val about = parts.getOrNull(1)?.let {
            val room = (limits.maxWidth - gap).coerceAtLeast(0)
            val left = room - name.maxIntrinsicWidth(limits.maxHeight)
            it.measure(Constraints(maxWidth = left.coerceAtLeast(room / 2)))
        }
        val room = limits.maxWidth - (about?.let { it.width + gap } ?: 0)
        val named = name.measure(Constraints(maxWidth = room.coerceAtLeast(0)))
        val height = maxOf(named.height, about?.height ?: 0)
        layout(limits.maxWidth, height) {
            named.placeRelative(0, (height - named.height) / 2)
            about?.placeRelative(if (atTheEnd) limits.maxWidth - about.width else named.width + gap, (height - about.height) / 2)
        }
    }
}
