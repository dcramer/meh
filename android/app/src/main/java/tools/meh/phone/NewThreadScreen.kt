package tools.meh.phone

import android.graphics.BitmapFactory
import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import org.json.JSONObject

private const val draft = "new"

@Composable
fun NewThreadScreen(gateway: Gateway, choosing: Choosing, showSidebar: (() -> Unit)?, started: (String) -> Unit) {
    val look = LocalLook.current
    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val column = ReadingColumn.within(maxWidth)
        val hidden = if (choosing.showsAll) Modifier.clearAndSetSemantics {} else Modifier
        Box(hidden) { NewThread(gateway, choosing, column, showSidebar, started) }
        OpenAllChoices(
            gateway, choosing.current.takeIf { choosing.showsAll }, column, null, choosing::pick, choosing::back
        )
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
    val focus = LocalFocusManager.current
    val projects = gateway.state.rows("projects")
    val last = gateway.lastProject
    val composing = gateway.start?.takeUnless { it.isNull("project") }?.str("project")?.ifEmpty { null }
    val initialPrompt = gateway.html.openPrompt
    val needsProject = gateway.newNeedsProject || gateway.html.openPrompt?.needsProject == true
    var selected by rememberSaveable(last) {
        mutableStateOf(if (needsProject) "" else initialPrompt?.project ?: composing ?: last)
    }
    var hasComposed by remember { mutableStateOf(false) }
    var starting by remember { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<String?>(null) }
    DisposableEffect(Unit) { onDispose { gateway.keepDrafts() } }
    LaunchedEffect(gateway.html.openPrompt) {
        val incoming = gateway.html.openPrompt ?: return@LaunchedEffect
        gateway.html.openPrompt = null
        trouble = null
        if (incoming.needsProject) {
            selected = ""
            hasComposed = true
            if (gateway.start == null || composing != null) {
                gateway.ask("compose")
            }
        } else {
            selected = incoming.project.orEmpty()
            hasComposed = true
            if (incoming.project != null && composing != incoming.project) {
                gateway.ask("compose", "project" to incoming.project)
            }
        }
    }
    LaunchedEffect(needsProject) {
        if (needsProject) {
            selected = ""
            hasComposed = true
            if (gateway.start == null || composing != null) {
                gateway.ask("compose")
            }
        }
    }
    val project = if (needsProject) {
        null
    } else {
        projects.find { it.str("id") == selected }
            ?: projects.find { it.str("id") == composing }
            ?: projects.firstOrNull()
    }
    val id = project?.str("id")
    val choices = gateway.start?.takeIf { composing == id }
    LaunchedEffect(id, choices?.toString()) { trouble = null }
    var lastComposing by remember { mutableStateOf(composing) }
    LaunchedEffect(composing) {
        val changed = composing != lastComposing
        lastComposing = composing
        if (changed && gateway.html.openPrompt == null && !needsProject && hasComposed && composing != null) {
            selected = composing
        }
    }
    LaunchedEffect(id, needsProject) {
        if (gateway.html.openPrompt == null && id != null && !needsProject && !(hasComposed && composing == id)) {
            hasComposed = true
            gateway.ask("compose", "project" to id)
        }
    }

    fun start(project: String) {
        if (starting) return
        starting = true
        trouble = null
        gateway.scope.launch {
            try {
                val thread = gateway.send(draft, json("ask" to "start", "project" to project))
                if (thread is String) {
                    gateway.lastProject = project
                    started(thread)
                }
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                trouble = error.message ?: "Couldn't start the thread."
            } finally {
                starting = false
            }
        }
    }

    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
        val left = if (showSidebar == null) column.margin else column.margin - (Size.row - Size.iconAlone) / 2
        val right = if (gateway.canCreateSpace) column.margin - (Size.row - Size.iconAlone) / 2 else column.margin
        Row(
            Modifier.fillMaxWidth().height(Size.bar.grown).padding(start = left, end = right),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (showSidebar != null) ShowSidebarButton(backToThreads = false, showSidebar)
            if (projects.isNotEmpty()) {
                Box(Modifier.weight(1f)) {
                    StartingAt(project?.str("name") ?: "Choose a project", choices, choosing)
                }
            } else {
                Spacer(Modifier.weight(1f))
            }
            if (gateway.canCreateSpace) {
                IconButton(Icons.space, "New space") {
                    focus.clearFocus()
                    gateway.openSpaceForm()
                }
            }
        }
        Column(Modifier.widthIn(max = ReadingColumn.reading + column.margin * 2).fillMaxWidth()) {
            if (projects.isEmpty()) {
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
                    if (notice.isNotEmpty() && notice != trouble) {
                        Text(notice, style = Type.control, color = look.quiet)
                    }
                    trouble?.let { FailedLine(it) }
                }
                if (gateway.canOperate) {
                    Composer(
                        gateway, draft, "What should we work on?", column, canSend = id != null && !starting, project = id
                    ) { id?.let(::start) }
                } else {
                    UnavailableBar("This ${deviceKind()} can only read threads.", column, icon = null)
                }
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
        AnimatedVisibility(isResting && maxHeight >= 193.dp, enter = fadeIn(moves), exit = fadeOut(moves)) {
            Column(
                Modifier.padding(column.margin),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(14.dp)
            ) {
                val scene = gateway.state.str("illustration")
                if (scene.isNotEmpty()) {
                    val assets = LocalContext.current.assets
                    val theme = if (look.isDark) "dark" else "light"
                    val drawing = remember(scene, theme) {
                        assets.open("greetings/$scene-$theme.png").use { BitmapFactory.decodeStream(it).asImageBitmap() }
                    }
                    Image(drawing, null, Modifier.size(228.dp, 93.dp), colorFilter = ColorFilter.tint(look.text))
                }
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
        Modifier.height(Size.bar.grown).onGloballyPositioned { choosing.title = it.boundsInRoot() }.getsFocusBackFrom(choosing.isOpen)
            .press(hasChoices, action = choosing::open).semantics {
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
            title?.obj("mark")?.let { ChoiceMarkView(it, 18.dp) }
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
                horizontalArrangement = Arrangement.spacedBy(5.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                one.obj("mark")?.let { ChoiceMarkView(it, 12.dp) }
                Text(
                    one.str("name"), maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = Type.label, color = look.quiet
                )
            }
        }
    }
}
