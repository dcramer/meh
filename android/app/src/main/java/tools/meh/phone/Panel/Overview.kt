package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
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
            "by" to screen.str("by"), "id" to screen.str("id"), "title" to str("name"), "about" to str("about")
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
    val look = LocalLook.current
    val listed = gateway.overview(thread)
    val live = listed?.rows("live").orEmpty()
    val things = listed?.rows("things").orEmpty()
    val all = listed?.str("all").orEmpty()
    val says = listed?.str("says").orEmpty()
    if (things.isNotEmpty() || says.isNotEmpty()) SideEffect { gateway.panelReady = true }
    Column(Modifier.fillMaxSize()) {
        PanelHeader(header, "Overview")
        LazyColumn(Modifier.fillMaxSize(), trail.listAt, contentPadding = around) {
            items(listed?.rows("panels").orEmpty(), { it.str("panel") }) { panel ->
                ListRow(
                    panel.str("icon"), panel.str("name"), panel.str("about"), panel.str("says"),
                    panel.counts(), hasFailed = panel.bool("failed")
                ) { trail.opens(panel) }
            }
            if (live.isNotEmpty() || things.isNotEmpty()) item("from") {
                Text(
                    listed?.str("from").orEmpty(),
                    Modifier.padding(start = 10.dp, top = 18.dp, end = 10.dp, bottom = 4.dp).semantics { heading() },
                    style = Type.besideTitle, color = look.quiet
                )
            }
            items(live + things, { it.str("id") }) { ThingRow(it) { open(gateway, thread, trail, it) } }
            if (all.isNotEmpty()) item("all") {
                ListRow("list", all, isNew = listed?.bool("all_has_news") == true, press = trail::listsAll)
            }
            if (says.isNotEmpty()) item("says") { Says(says) }
            if (listed?.bool("is_loading") == true) item("loading") { PanelLoading(Modifier.fillMaxWidth().height(48.dp)) }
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
private fun ListRow(
    icon: String,
    name: String,
    about: String = "",
    note: String = "",
    counts: Counts? = null,
    isNew: Boolean = false,
    hasFailed: Boolean = false,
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
            Text(name, style = Type.reading, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (about.isNotEmpty()) {
                Text(about, style = Type.besideTitle, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        if (hasFailed) Dot(look.failed, Modifier.semantics { contentDescription = "Failed" })
        if (isNew) Dot(look.news, Modifier.semantics { contentDescription = "New" })
        if (note.isNotEmpty()) Text(note, style = Type.note, color = look.faint, maxLines = 1)
        counts?.let { LineCounts(it) }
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
