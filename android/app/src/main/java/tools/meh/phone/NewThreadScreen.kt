package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun NewThreadScreen(gateway: Gateway, showSidebar: (() -> Unit)?, started: (String) -> Unit) {
    val look = LocalLook.current
    val projects = gateway.state.rows("projects")
    val last = gateway.lastProject
    var selected by rememberSaveable(last) { mutableStateOf(last) }
    val project = projects.find { it.str("id") == selected } ?: projects.firstOrNull()
    val id = project?.str("id")
    val choices = gateway.start?.takeIf { it.str("project") == id }
    LaunchedEffect(id) {
        if (id != null) gateway.ask("compose", "project" to id)
    }

    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val column = ReadingColumn.within(maxWidth)
        val left = if (showSidebar == null) column.margin else column.margin - (Size.row - Size.icon) / 2
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            Row(
                Modifier.fillMaxWidth().height(Size.bar).padding(start = left, end = column.margin),
                verticalAlignment = Alignment.CenterVertically
            ) {
                if (showSidebar != null) IconButton("panel-left", "Show the sidebar", action = showSidebar)
                if (project != null) PlaceMenu(gateway, projects, project, choices) {
                    gateway.trouble = null
                    selected = it
                }
            }
            Column(Modifier.widthIn(max = ReadingColumn.reading + column.margin * 2).fillMaxWidth()) {
                if (id == null) {
                    Text(
                        "There are no projects yet. Add one on your computer, under Settings, then Projects.",
                        Modifier.padding(column.margin), style = Type.reading, color = look.quiet
                    )
                } else {
                    val focus = LocalFocusManager.current
                    val keyboard = WindowInsets.ime.getBottom(LocalDensity.current) > 0
                    BoxWithConstraints(
                        Modifier.fillMaxWidth().weight(1f)
                            .pointerInput(focus) { detectTapGestures { focus.clearFocus() } },
                        contentAlignment = Alignment.Center
                    ) {
                        if (!keyboard && maxHeight >= 146.dp) {
                            Column(
                                Modifier.padding(column.margin),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(14.dp)
                            ) {
                                Icon("meh-face", 46.dp)
                                Text(
                                    gateway.state.str("greeting"), Modifier.semantics { heading() },
                                    style = Type.greeting, color = look.text, textAlign = TextAlign.Center
                                )
                            }
                        }
                    }
                    Column(
                        Modifier.padding(horizontal = column.margin),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        val notice = choices?.str("notice").orEmpty()
                        if (notice.isNotEmpty() && notice != gateway.trouble) {
                            Text(notice, style = Type.control, color = look.quiet)
                        }
                        gateway.trouble?.let { FailedLine(it) }
                    }
                    MessageBox(
                        gateway, "new", "What should we work on?", choices?.obj("models"),
                        project = id, started = started
                    )
                }
            }
        }
    }
}

@Composable
private fun PlaceMenu(
    gateway: Gateway,
    projects: List<JSONObject>,
    project: JSONObject,
    choices: JSONObject?,
    pick: (String) -> Unit
) {
    val look = LocalLook.current
    var expanded by remember { mutableStateOf(false) }
    val where = choices?.str("runsOn").orEmpty()
    Box {
        Column(
            Modifier.height(Size.bar).press { expanded = true }.semantics { heading() },
            verticalArrangement = Arrangement.spacedBy(1.dp, Alignment.CenterVertically)
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(7.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    project.str("name"), Modifier.weight(1f, fill = false),
                    maxLines = 1, overflow = TextOverflow.Ellipsis, style = Type.barTitle, color = look.text
                )
                Icon("chevron-down", 13.dp)
            }
            if (where.isNotEmpty()) {
                Text(where, maxLines = 1, overflow = TextOverflow.Ellipsis, style = Type.besideTitle, color = look.quiet)
            }
        }
        ChoiceMenu(expanded, { expanded = false }) {
            MenuTitle("Project")
            Choices(projects, chosen = { it.str("id") == project.str("id") }) {
                expanded = false
                pick(it.str("id"))
            }
            if (choices != null && where.isNotEmpty()) {
                MenuTitle("Runs on")
                Choices(choices.rows("places")) {
                    expanded = false
                    gateway.trouble = null
                    gateway.ask("run_on", "device" to it.opt("device"))
                }
            }
        }
    }
}
