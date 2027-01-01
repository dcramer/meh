package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
internal fun LooksAtService(gateway: Gateway, account: JSONObject?) {
    val owner = account?.str("owner") ?: return
    LaunchedEffect(owner) { gateway.lookAtService(owner) }
    DisposableEffect(owner) { onDispose { gateway.lookAtService(null) } }
}

@Composable
internal fun ServiceMenu(gateway: Gateway, account: JSONObject?) {
    val more = account?.rows("more").orEmpty()
    if (account == null || more.isEmpty()) return
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton("ellipsis", "More") { open = true }
        Menu(open, { open = false }, 224.dp) {
            for (act in more) MenuChoice(act.str("words")) {
                open = false
                gateway.act(act, account.str("owner"))
            }
        }
    }
}

@Composable
internal fun ServiceAccessRow(access: JSONObject) {
    val look = LocalLook.current
    val all = access.str("all")
    var showsAll by rememberSaveable { mutableStateOf(false) }
    Panel {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text("Access", Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                if (all.isNotEmpty()) {
                    PlainButton(if (showsAll) "Show less" else "Show all") { showsAll = !showsAll }
                }
            }
            SelectionContainer {
                Text(
                    if (showsAll && all.isNotEmpty()) all else access.str("brief"),
                    style = Type.mono(Size.label), color = look.quiet
                )
            }
        }
    }
}

@Composable
internal fun ServiceToolsGroup(gateway: Gateway, account: JSONObject?) {
    val look = LocalLook.current
    val tools = account?.let { gateway.servicePage(it.str("owner")) }?.obj("tools") ?: return
    val all = tools.rows("all")
    var unfolded by rememberSaveable { mutableStateOf("") }
    var showsAll by rememberSaveable { mutableStateOf(false) }
    RowGroup("Tools") {
        when {
            tools.bool("search") -> Setting(
                tools.str("count"), tools.str("can_change"), leading = { Icon("wrench") }
            ) { showsAll = true }
            all.isEmpty() -> Panel { Text(tools.str("count"), style = Type.control, color = look.quiet) }
            else -> {
                for (tool in all) ServiceToolRow(tool, unfolded) { unfolded = it }
            }
        }
    }
    if (showsAll && tools.bool("search")) ServiceToolsSheet(tools) { showsAll = false }
}

@Composable
private fun ServiceToolsSheet(tools: JSONObject, done: () -> Unit) {
    val look = LocalLook.current
    val kinds = tools.strings("kinds")
    var typed by rememberSaveable { mutableStateOf("") }
    var kind by rememberSaveable { mutableStateOf("") }
    var unfolded by rememberSaveable { mutableStateOf("") }
    val chosen = if (kind in kinds) kind else kinds.firstOrNull().orEmpty()
    val found = remember(tools, typed, chosen) {
        val words = typed.split(' ').filter { it.isNotEmpty() }
        val isAll = kinds.isEmpty() || chosen == kinds.first()
        tools.rows("all").filter { tool ->
            val said = "${tool.str("name")} ${tool.obj("details")?.str("about").orEmpty()}"
            (isAll || tool.str("kind") == chosen) && words.all { said.contains(it, ignoreCase = true) }
        }
    }
    Sheet(dismiss = done, large = true) {
        Row(Modifier.fillMaxWidth().height(Size.bar.grown), verticalAlignment = Alignment.CenterVertically) {
            Spacer(Modifier.width(80.dp))
            Text(
                "Tools", Modifier.weight(1f).semantics { heading() }, style = Type.barTitle, color = look.text,
                textAlign = TextAlign.Center, maxLines = 1, overflow = TextOverflow.Ellipsis
            )
            Box(Modifier.width(80.dp).height(Size.row).press(action = done), Alignment.Center) {
                Text("Done", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
            }
        }
        Column(
            Modifier.align(Alignment.CenterHorizontally).widthIn(max = 640.dp).fillMaxWidth().fillMaxHeight(0.92f)
                .padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp)
        ) {
            val about = tools.str("about")
            if (about.isNotEmpty()) Text(about, style = Type.note, color = look.quiet)
            FilterField("Search tools", typed, hasIcon = true) { typed = it }
            if (kinds.size > 1) WordSegments(kinds, chosen) { kind = it }
            if (found.isEmpty()) {
                Text("No matches.", style = Type.control, color = look.quiet)
                return@Column
            }
            LazyColumn(Modifier.weight(1f, fill = false).padding(bottom = 16.dp)) {
                itemsIndexed(found) { at, tool ->
                    Box(Modifier.listedRow(at == 0, at == found.lastIndex)) {
                        ServiceToolRow(tool, unfolded) { unfolded = it }
                    }
                }
                val leftOut = tools.str("left_out")
                if (leftOut.isNotEmpty()) item {
                    Text(
                        leftOut, Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                        style = Type.label, color = look.quiet
                    )
                }
            }
        }
    }
}

@Composable
private fun ServiceToolRow(tool: JSONObject, unfolded: String, unfold: (String) -> Unit) {
    val name = tool.str("name")
    val details = tool.obj("details")
    val isOpen = details != null && unfolded == name
    Panel {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (details == null) ToolHead(tool, isOpen = false, opens = false)
            else Box(
                Modifier.press { unfold(if (isOpen) "" else name) }.semantics(mergeDescendants = true) {
                    stateDescription = if (isOpen) "Expanded" else "Collapsed"
                }
            ) { ToolHead(tool, isOpen, opens = true) }
            if (details != null && isOpen) ToolDetails(details)
        }
    }
}

@Composable
private fun ToolHead(tool: JSONObject, isOpen: Boolean, opens: Boolean) {
    val look = LocalLook.current
    val brief = tool.str("brief")
    val tag = tool.str("tag")
    Row(
        Modifier.fillMaxWidth().heightIn(min = 40.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(tool.str("name"), style = Type.mono(Size.control, FontWeight.SemiBold), color = look.text)
            if (!isOpen && brief.isNotEmpty()) {
                Text(brief, style = Type.control, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        if (tag.isNotEmpty()) Text(
            tag,
            Modifier.background(look.raise2, RoundedCornerShape(Rounded.control)).padding(horizontal = 6.dp),
            style = Type.note, color = look.quiet, maxLines = 1
        )
        if (opens) Icon("chevron-down", 14.dp, modifier = Modifier.rotate(if (isOpen) 0f else -90f))
    }
}

@Composable
private fun ToolDetails(details: JSONObject) {
    val look = LocalLook.current
    val about = details.str("about")
    val takes = details.rows("takes")
    Column(Modifier.padding(bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(details.str("says"), style = Type.control, color = look.quiet)
        if (about.isNotEmpty()) Text(about, style = Type.control, color = look.text)
        if (takes.isNotEmpty()) Column(
            Modifier.fillMaxWidth().outlined(RoundedCornerShape(Rounded.card)).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Text("Takes", style = Type.note, color = look.quiet)
            for (one in takes) Taken(one)
        }
        if (details.bool("is_shortened")) {
            Text("There's more than fits here.", style = Type.control, color = look.quiet)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Taken(one: JSONObject) {
    val look = LocalLook.current
    val its = one.str("is")
    val about = one.str("about")
    val choices = one.str("choices")
    Column(Modifier.semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(one.str("name"), Modifier.alignByBaseline(), style = Type.mono(Size.label), color = look.text)
            if (its.isNotEmpty()) Text(its, Modifier.alignByBaseline(), style = Type.control, color = look.quiet)
        }
        if (about.isNotEmpty()) Text(about, style = Type.control, color = look.quiet)
        if (choices.isNotEmpty()) Text(choices, style = Type.mono(Size.label), color = look.quiet)
    }
}
