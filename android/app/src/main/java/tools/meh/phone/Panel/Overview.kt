package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private val around = PaddingValues(start = 8.dp, top = 8.dp, end = 8.dp, bottom = 20.dp)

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
    val url = row.obj("opens")?.str("url").orEmpty()
    if (url.isNotEmpty()) gateway.ask("open_page", "thread" to thread, "url" to url) else row.asPanel()?.let(trail::opens)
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
    val spaceDocuments = space?.rows("documents").orEmpty()
    val spaceProjects = space?.rows("projects").orEmpty()
    val focus = LocalFocusManager.current
    val subthreads = listed?.obj("subthreads")
    val subRows = subthreads?.rows("rows").orEmpty()
    val allSubs = subthreads?.str("all").orEmpty()
    val workingSubs = remember(subRows) {
        subRows.filter { it.str("state") == "working" && it.bool("working") }.map { it.str("thread") }
    }
    val subTurnCount = workingSubs.size.coerceAtLeast(1)
    val live = listed?.rows("live").orEmpty()
    val things = listed?.rows("things").orEmpty()
    val allArtifacts = listed?.rows("artifacts").orEmpty()
    var showArchivedArtifacts by remember(thread) { mutableStateOf(false) }
    val archivedArtifactsCount = listed?.optInt("archived_artifacts_count", 0)
        ?: allArtifacts.count { it.bool("archived") }
    val artifacts = if (showArchivedArtifacts) allArtifacts else allArtifacts.filter { !it.bool("archived") }
    val all = listed?.str("all").orEmpty()
    val says = listed?.str("says").orEmpty()
    if (space != null || subthreads != null || allArtifacts.isNotEmpty() || things.isNotEmpty() || says.isNotEmpty()) {
        SideEffect { gateway.panelReady = true }
    }
    val look = LocalLook.current
    Column(Modifier.fillMaxSize()) {
        PanelHeader(header, "Overview")
        LazyColumn(Modifier.fillMaxSize(), trail.listAt, contentPadding = around) {
            item("context") { if (context != null) ContextCard(context) }
            if (spaceDocuments.isNotEmpty() || spaceProjects.isNotEmpty()) {
                item("space-card") {
                    SpaceOverviewCard(
                        gateway = gateway,
                        documents = spaceDocuments,
                        projects = spaceProjects,
                        openDocument = { doc ->
                            focus.clearFocus()
                            trail.opens(doc)
                        },
                        openProject = { projectId ->
                            focus.clearFocus()
                            gateway.composeProject(projectId)
                            gateway.ask("chose", "thread" to null)
                            trail.go(Place.New)
                        }
                    )
                }
            }
            items(listed?.rows("panels").orEmpty(), { it.str("panel") }) { panel ->
                ListRow(
                    panel.str("icon"), panel.str("name"), panel.str("about"), panel.str("says"),
                    panel.counts(), hasFailed = panel.bool("failed")
                ) { trail.opens(panel) }
            }
            if (allArtifacts.isNotEmpty()) {
                item("artifacts") {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(
                                start = 10.dp,
                                top = if (archivedArtifactsCount > 0) 6.dp else 18.dp,
                                end = 10.dp,
                                bottom = if (archivedArtifactsCount > 0) 0.dp else 4.dp
                            ),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            "Artifacts",
                            Modifier.weight(1f).semantics { heading() },
                            style = Type.besideTitle,
                            color = look.quiet
                        )
                        if (archivedArtifactsCount > 0) {
                            Box(
                                Modifier
                                    .heightIn(min = Size.row)
                                    .press { showArchivedArtifacts = !showArchivedArtifacts }
                                    .padding(horizontal = 4.dp),
                                contentAlignment = Alignment.Center
                            ) {
                                Text(
                                    if (showArchivedArtifacts) "Hide archived" else "Show archived ($archivedArtifactsCount)",
                                    style = Type.besideTitle,
                                    color = look.quiet
                                )
                            }
                        }
                    }
                }
                items(artifacts, { "artifact:" + it.str("id") }) { item ->
                    val isArchived = item.bool("archived")
                    val scope = item.str("scope")
                    val ver = item.optInt("version", 0).takeIf { it > 0 }?.let { "v$it" }.orEmpty()
                    val whenText = item.str("when")
                    val hasErrors = item.bool("has_errors") && !isArchived
                    val meta = listOf(if (isArchived) "Archived" else "", scope, ver, whenText)
                        .filter { it.isNotEmpty() }
                        .joinToString(" · ")
                    val subtitle = if (hasErrors) "Error · $meta" else meta
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 4.dp)
                            .alpha(if (isArchived) 0.65f else 1f)
                            .clip(RoundedCornerShape(10.dp))
                            .background(look.raise)
                            .press {
                                trail.opens(json("artifact" to item.str("id"), "name" to item.str("name")))
                            }
                            .padding(horizontal = 10.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Box(
                            Modifier
                                .size(34.dp)
                                .clip(RoundedCornerShape(8.dp))
                                .background(look.panel),
                            contentAlignment = Alignment.Center
                        ) {
                            Icon(item.str("icon"), size = 16.dp, color = look.text)
                        }
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                item.str("name"),
                                style = Type.sans(Size.control, FontWeight.Medium),
                                color = look.text,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                            Text(
                                subtitle,
                                style = Type.besideTitle,
                                color = if (hasErrors) look.failed else look.quiet,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        Icon("chevron-right", size = 14.dp, color = look.faint)
                    }
                }
            }
            if (subthreads != null) {
                item("subthreads") { SectionHeading("Subthreads") }
                items(subRows, { "sub:" + it.str("thread") }) { row ->
                    val id = row.str("thread")
                    val turnIndex = workingSubs.indexOf(id).coerceAtLeast(0)
                    SubthreadPanelRow(row, turnIndex, subTurnCount) {
                        focus.clearFocus()
                        trail.opensFromPanel(id)
                    }
                }
                if (allSubs.isNotEmpty()) item("all-subthreads") {
                    ListRow("list", allSubs, isQuiet = true, hasChevron = true, press = trail::listsSubthreads)
                }
            }
            if (live.isNotEmpty() || things.isNotEmpty()) item("from") {
                SectionHeading(listed?.str("from").orEmpty())
            }
            items(live + things, { it.str("id") }) { ThingRow(it) { open(gateway, thread, trail, it) } }
            if (all.isNotEmpty()) item("all") {
                ListRow("list", all, isNew = listed?.bool("all_has_news") == true, isQuiet = true, hasChevron = true, press = trail::listsAll)
            }
            if (space != null) {
                item("space") { SectionHeading("About this Space") }
                items(space.rows("facts"), { "fact:" + it.str("name") }) { SpaceFactRow(it.str("name"), it.str("says")) }
                item("space-note") {
                    Text(
                        space.str("note"), Modifier.padding(start = 10.dp, top = 8.dp, end = 10.dp),
                        style = Type.besideTitle, color = LocalLook.current.quiet
                    )
                }
            }
            if (says.isNotEmpty()) item("says") { Says(says) }
            if (listed?.bool("is_loading") == true) item("loading") { PanelLoading(Modifier.fillMaxWidth().height(48.dp)) }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SpaceOverviewCard(
    gateway: Gateway,
    documents: List<JSONObject>,
    projects: List<JSONObject>,
    openDocument: (JSONObject) -> Unit,
    openProject: (String) -> Unit
) {
    val look = LocalLook.current
    Column(
        Modifier
            .fillMaxWidth()
            .padding(start = 10.dp, top = 4.dp, end = 10.dp, bottom = 6.dp)
            .clip(RoundedCornerShape(Rounded.card))
            .background(look.raise)
    ) {
        documents.forEachIndexed { index, doc ->
            if (index > 0) {
                Box(Modifier.fillMaxWidth().height(1.dp).background(look.line))
            }
            val name = doc.str("name")
            val icon = doc.str("icon")
            val blocks = doc.optJSONArray("blocks")
            val truncated = doc.bool("truncated")
            val message = doc.str("message")
            Column(
                Modifier
                    .fillMaxWidth()
                    .press { openDocument(doc) }
                    .semantics(mergeDescendants = true) {}
                    .padding(horizontal = 12.dp, vertical = 11.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(icon, 15.dp, look.quiet)
                    Text(
                        name,
                        Modifier.weight(1f),
                        style = Type.sans(Size.control, FontWeight.Medium),
                        color = look.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    Icon("chevron-right", 14.dp, look.faint)
                }
                if (blocks != null && blocks.length() > 0) {
                    CompactMarkdownPreview(gateway, blocks, truncated)
                } else if (message.isNotEmpty()) {
                    Text(
                        message,
                        style = Type.besideTitle,
                        color = look.faint,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
        if (projects.isNotEmpty()) {
            if (documents.isNotEmpty()) {
                Box(Modifier.fillMaxWidth().height(1.dp).background(look.line))
            }
            Column(
                Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    "Projects",
                    Modifier.semantics { heading() },
                    style = Type.note,
                    color = look.faint
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    for (project in projects) {
                        val id = project.str("id")
                        val projectName = project.str("name")
                        Row(
                            Modifier
                                .heightIn(min = 38.dp)
                                .clip(RoundedCornerShape(Rounded.control))
                                .background(look.raise2)
                                .press { openProject(id) }
                                .semantics(mergeDescendants = true) {
                                    contentDescription = "Project: $projectName"
                                    onClick(label = "Start a new thread in $projectName", action = null)
                                }
                                .padding(horizontal = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            ProjectIconView(project.obj("project_icon"), 16.dp)
                            Text(
                                projectName,
                                style = Type.control,
                                color = look.text,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ContextCard(context: JSONObject) {
    val look = LocalLook.current
    val says = context.str("says")
    val level = if (context.bool("is_high")) look.text else look.quiet
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(look.raise)
            .padding(start = 14.dp, top = 12.dp, end = 14.dp, bottom = 14.dp)
            .clearAndSetSemantics { contentDescription = "Context, $says" },
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Context", Modifier.weight(1f), style = Type.control, color = look.text)
            Text(says, style = Type.control, color = level)
        }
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
    val inset = Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp).semantics(mergeDescendants = true) {}
    if (LocalDensity.current.isLargeText) Column(inset, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(name, style = Type.reading, color = look.quiet)
        Text(says, style = Type.reading, color = look.text)
    } else Row(inset, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(name, style = Type.reading, color = look.quiet)
        Text(says, Modifier.weight(1f), style = Type.reading, color = look.text, textAlign = TextAlign.End)
    }
}

@Composable
private fun SectionHeading(title: String) {
    Text(
        title,
        Modifier.padding(start = 10.dp, top = 18.dp, end = 10.dp, bottom = 4.dp).semantics { heading() },
        style = Type.besideTitle, color = LocalLook.current.quiet
    )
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
                        visibleKeys.contains("row:$id") && !ordered.contains(id)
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
            Modifier.padding(start = 10.dp, top = 10.dp, end = 10.dp, bottom = 4.dp), hasIcon = true, change = trail::finds
        )
        LazyColumn(Modifier.fillMaxSize(), list, contentPadding = around) {
            groups.forEachIndexed { index, group ->
                val name = group.str("name")
                item("head:$name") {
                    Row(
                        Modifier.fillMaxWidth()
                            .padding(start = 10.dp, top = if (index == 0) 10.dp else 18.dp, end = 10.dp, bottom = 4.dp)
                            .semantics(mergeDescendants = true) { heading() },
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(name, Modifier.weight(1f), style = Type.besideTitle, color = look.quiet)
                        Text(
                            group.optInt("count").toString(),
                            style = Type.note.copy(fontFeatureSettings = "tnum"),
                            color = look.faint
                        )
                    }
                }
                items(group.rows("rows"), { "row:" + it.str("thread") }) { row ->
                    val id = row.str("thread")
                    val turnIndex = workingIds.indexOf(id).coerceAtLeast(0)
                    SubthreadPanelRow(row, turnIndex, turnCount) {
                        focus.clearFocus()
                        trail.opensFromPanel(id)
                    }
                }
            }
            if (says.isNotEmpty()) item("says") { Says(says) }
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
            Modifier.padding(start = 10.dp, top = 10.dp, end = 10.dp, bottom = 4.dp), hasIcon = true, change = trail::finds
        )
        LazyColumn(Modifier.fillMaxSize(), list, contentPadding = around) {
            items(rows, { it.str("id") }) {
                ThingRow(it) {
                    focus.clearFocus()
                    open(gateway, thread, trail, it)
                }
            }
            if (says.isNotEmpty()) item("says") { Says(says) }
            if (listed?.bool("is_loading") == true) item("loading") { PanelLoading(Modifier.fillMaxWidth().height(48.dp)) }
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
private fun Says(words: String) {
    Text(words, Modifier.padding(horizontal = 10.dp, vertical = 14.dp), style = Type.control, color = LocalLook.current.quiet)
}

@Composable
private fun ThingRow(row: JSONObject, press: () -> Unit) {
    ListRow(row.str("icon"), row.str("name"), row.str("about"), row.str("when"), isNew = row.bool("is_new"), press = press)
}

@Composable
private fun SubthreadPanelRow(row: JSONObject, turnIndex: Int, turnCount: Int, press: () -> Unit) {
    val look = LocalLook.current
    val group = row.str("group")
    val isDone = group == "done"
    val asks = if (group == "needs_you") row.str("asks") else ""
    val hasAsks = asks.isNotEmpty()
    val pr = row.obj("pr")
    val age = row.str("age")
    val said = listOf(row.str("title"), asks, row.str("says"), age).filter { it.isNotEmpty() }.joinToString(", ")
    Row(
        Modifier.fillMaxWidth()
            .heightIn(min = 48.dp)
            .press(action = press)
            .semantics(mergeDescendants = true) { contentDescription = said }
            .padding(horizontal = 10.dp, vertical = if (hasAsks) 10.dp else 0.dp),
        verticalAlignment = if (hasAsks) Alignment.Top else Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Box(Modifier.padding(top = if (hasAsks) 2.dp else 0.dp)) {
            StateMark(row.str("state"), row.bool("working"), turnIndex, turnCount, Size.markColumn)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                row.str("title"),
                style = if (isDone) Type.reading else Type.reading.copy(fontWeight = FontWeight.Medium),
                color = if (isDone) look.quiet else look.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            if (hasAsks) {
                Text(
                    asks,
                    style = Type.besideTitle,
                    color = look.quiet,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
        if (pr != null || age.isNotEmpty()) {
            Row(
                Modifier.padding(top = if (hasAsks) 3.dp else 0.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                pr?.let { PullRequestIcon(it) }
                if (age.isNotEmpty()) {
                    Text(
                        age,
                        style = Type.note.copy(fontFeatureSettings = "tnum"),
                        color = look.faint,
                        maxLines = 1
                    )
                }
            }
        }
    }
}

@Composable
private fun ListRow(
    icon: String,
    name: String,
    about: String = "",
    note: String = "",
    counts: Counts? = null,
    isNew: Boolean = false,
    hasFailed: Boolean = false,
    isQuiet: Boolean = false,
    hasChevron: Boolean = false,
    press: () -> Unit
) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).press(action = press).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        Icon(icon, Size.iconAlone)
        SharesItsRoom(Modifier.weight(1f)) {
            Text(name, style = Type.reading, color = if (isQuiet) look.quiet else look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (about.isNotEmpty()) {
                Text(about, style = Type.besideTitle, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        if (hasFailed) Dot(look.failed, Modifier.semantics { contentDescription = "Failed" })
        if (isNew) Dot(look.news, Modifier.semantics { contentDescription = "New" })
        if (note.isNotEmpty()) Text(note, style = Type.note, color = look.faint, maxLines = 1)
        counts?.let { LineCounts(it) }
        if (hasChevron) Icon("chevron-right", 16.dp, look.faint)
    }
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
