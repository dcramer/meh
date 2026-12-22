package tools.meh.phone

import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private const val draft = "new"

@Composable
fun NewThreadScreen(gateway: Gateway, choosing: Choosing, showSidebar: (() -> Unit)?, started: (String) -> Unit) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val moves = if (LocalStill.current) 0 else Motion.usual
    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val column = ReadingColumn.within(maxWidth)
        val hidden = if (choosing.showsAll) Modifier.clearAndSetSemantics {} else Modifier
        Box(hidden) { NewThread(gateway, choosing, column, showSidebar, started) }
        var all by remember { mutableStateOf<JSONObject?>(null) }
        if (choosing.showsAll) choosing.current?.let { SideEffect { all = it } }
        LaunchedEffect(choosing.showsAll) { if (choosing.showsAll) focus.clearFocus() }
        AnimatedVisibility(
            choosing.showsAll,
            enter = slideInVertically(tween<IntOffset>(moves, easing = Motion.curve)) { it },
            exit = slideOutVertically(tween<IntOffset>(moves, easing = Motion.curve)) { it }
        ) {
            (choosing.current ?: all)?.let { AllChoices(gateway, choosing, it, column) }
        }
    }
}

@Composable
private fun NewThread(
    gateway: Gateway,
    choosing: Choosing,
    column: ReadingColumn,
    showSidebar: (() -> Unit)?,
    started: (String) -> Unit
) {
    val look = LocalLook.current
    val projects = gateway.state.rows("projects")
    val last = gateway.lastProject
    val composing = gateway.start?.str("project").orEmpty()
    var selected by rememberSaveable(last) { mutableStateOf(last) }
    var hasComposed by remember { mutableStateOf(false) }
    var starting by remember { mutableStateOf(false) }
    val project = projects.find { it.str("id") == selected } ?: projects.firstOrNull()
    val id = project?.str("id")
    val choices = gateway.start?.takeIf { composing == id }
    LaunchedEffect(composing) { if (hasComposed && composing.isNotEmpty()) selected = composing }
    LaunchedEffect(id) {
        if (id != null && !(hasComposed && composing == id)) {
            hasComposed = true
            gateway.ask("compose", "project" to id)
        }
    }

    fun start(project: String) {
        if (starting) return
        starting = true
        val words = gateway.drafts[draft].orEmpty()
        gateway.scope.launch {
            try {
                val thread = gateway.send(draft, json("ask" to "start", "project" to project))
                if (thread is String) {
                    gateway.lastProject = project
                    if (gateway.drafts[draft] == words) gateway.type(draft, "")
                    started(thread)
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                gateway.trouble = error.message
            } finally {
                starting = false
            }
        }
    }

    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
        val left = if (showSidebar == null) column.margin else column.margin - (Size.row - Size.iconAlone) / 2
        Row(
            Modifier.fillMaxWidth().height(Size.bar).padding(start = left, end = column.margin),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (showSidebar != null) IconButton("panel-left", "Show the sidebar", action = showSidebar)
            if (project != null) StartingAt(project.str("name"), choices, choosing)
        }
        Column(Modifier.widthIn(max = ReadingColumn.reading + column.margin * 2).fillMaxWidth()) {
            if (id == null) {
                Text(
                    "There are no projects yet. Add one on your computer, under Settings, then Projects.",
                    Modifier.padding(column.margin), style = Type.reading, color = look.quiet
                )
            } else {
                Greeting(gateway, choosing, column, Modifier.weight(1f))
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
                Composer(
                    gateway, draft, "What should we work on?", column, canSend = !starting, project = id
                ) { start(id) }
            }
        }
    }
}

@Composable
private fun Greeting(gateway: Gateway, choosing: Choosing, column: ReadingColumn, modifier: Modifier) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val moves = tween<Float>(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    val hasKeyboard = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    val isResting = !hasKeyboard && gateway.drafts[draft].isNullOrBlank() && !gateway.speech.talks(draft) && !choosing.isOpen
    BoxWithConstraints(
        modifier.fillMaxWidth().pointerInput(focus) { detectTapGestures { focus.clearFocus() } },
        contentAlignment = Alignment.Center
    ) {
        AnimatedVisibility(isResting && maxHeight >= 146.dp, enter = fadeIn(moves), exit = fadeOut(moves)) {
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
}

@Composable
private fun StartingAt(name: String, choices: JSONObject?, choosing: Choosing) {
    val look = LocalLook.current
    val title = choices?.obj("title")
    val under = title?.rows("under").orEmpty()
    val hasChoices = choices?.rows("lists").orEmpty().isNotEmpty()
    Column(
        Modifier.height(Size.bar).onGloballyPositioned { choosing.title = it.boundsInRoot() }
            .press(hasChoices, choosing::open).semantics {
                heading()
                contentDescription = title?.str("said") ?: name
            },
        verticalArrangement = Arrangement.spacedBy(1.dp, Alignment.CenterVertically)
    ) {
        Row(
            Modifier.clearAndSetSemantics {},
            horizontalArrangement = Arrangement.spacedBy(7.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                title?.str("name") ?: name, Modifier.weight(1f, fill = false),
                maxLines = 1, overflow = TextOverflow.Ellipsis, style = Type.barTitle, color = look.text
            )
            if (hasChoices) Icon("chevron-down", 13.dp)
        }
        if (under.isNotEmpty()) Row(
            Modifier.clearAndSetSemantics {}, horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            for (one in under) Row(
                Modifier.weight(1f, fill = false),
                horizontalArrangement = Arrangement.spacedBy(5.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                one.obj("mark")?.let { ChoiceMarkView(it, 12.dp) }
                Text(
                    one.str("name"), maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = Type.besideTitle, color = look.quiet
                )
            }
        }
    }
}
