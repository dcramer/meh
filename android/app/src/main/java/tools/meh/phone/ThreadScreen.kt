package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun ThreadScreen(gateway: Gateway, card: ThreadCard, thread: String, trail: Trail, showSidebar: (() -> Unit)?) {
    val look = LocalLook.current
    val info = gateway.info(thread)
    val waiting = gateway.pageWaiting[thread] ?: "loading"
    val next = if (gateway.answered[thread] == true) gateway.needsYou.firstOrNull { it != thread } else null
    val space = info?.obj("space")
    val unavailable = space?.str("unavailable").orEmpty()
    val livesAway = if (info != null && !info.bool("is_there")) {
        "${info.str("worker_name")} is ${info.str("worker_state").lowercase()}, and this conversation lives there"
    } else null
    BackHandler(gateway.canDismiss && !LocalCovered.current) { gateway.ask("dismiss") }

    BoxWithConstraints(Modifier.fillMaxSize().background(look.ink)) {
        val column = ReadingColumn.within(maxWidth)
        val hidden = if (card.showsAll) Modifier.clearAndSetSemantics {} else Modifier
        Column(hidden.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            TopBar(gateway, card, thread, trail, column, showSidebar)
            Box(Modifier.fillMaxWidth().weight(1f)) {
                PageView(gateway)
                when (waiting) {
                    "loading" -> Cover(null)
                    "gone" -> Cover("This thread was deleted.")
                    "crashed" -> Cover("This conversation keeps crashing. Open another thread and come back to try again.")
                    "offline" -> Cover(livesAway?.let { "$it. It'll open once ${info?.str("worker_name")} is back." })
                }
            }
            Column(Modifier.widthIn(max = ReadingColumn.reading + column.margin * 2).fillMaxWidth()) {
                if (next != null) {
                    NextBar(gateway.info(next)?.str("title").orEmpty(), column) {
                        gateway.answered.remove(thread)
                        trail.open(next)
                    }
                }
                if (info != null && !info.isNull("usage_says")) {
                    UsageLine(info.str("usage_says"), column) { gateway.showsUsage = info.str("profile") }
                }
                if (info != null && space?.bool("picks_its_model") == true) {
                    StartsWith(gateway, card, thread, info, space, column)
                }
                if (unavailable.isNotEmpty()) {
                    UnavailableBar(unavailable, column)
                } else if (!gateway.canOperate) {
                    UnavailableBar("This ${deviceKind()} can only read threads.", column, icon = null)
                } else if (info?.bool("expired") == true) {
                    Box(Modifier.padding(horizontal = column.margin, vertical = column.besideGround)) {
                        PlainButton("Continue in a new thread") {
                            gateway.keepDrafts()
                            gateway.ask("continue", "thread" to thread)
                        }
                    }
                } else key(thread) { ThreadComposer(gateway, thread, column) }
            }
        }
        OpenAllChoices(
            gateway, card.list(gateway).takeIf { card.showsAll }, column, thread, { card.pick(gateway, it) }, card::back
        )
    }
}

@Composable
private fun ThreadComposer(gateway: Gateway, thread: String, column: ReadingColumn) {
    val info = gateway.info(thread)
    val prompt = info?.str("prompt") ?: "Reply"
    val stoppable = info?.bool("stoppable") == true
    var sending by remember { mutableStateOf(false) }
    var justSent by remember { mutableStateOf(false) }
    var stopping by remember(stoppable) { mutableStateOf(false) }

    fun send() {
        if (sending) return
        sending = true
        justSent = true
        gateway.scope.launch {
            delay(500)
            justSent = false
        }
        gateway.scope.launch {
            try {
                val origin = gateway.artifactOrigin[thread]
                if (origin != null) {
                    if (gateway.attached[thread].orEmpty().isNotEmpty()) {
                        gateway.toast("cant", "Artifact messages can't include attachments.")
                    } else {
                        val text = gateway.drafts[thread].orEmpty()
                        gateway.request(
                            json(
                                "ask" to "send_artifact_message",
                                "thread" to thread,
                                "artifact" to origin.artifact,
                                "name" to origin.name,
                                "text" to text
                            )
                        )
                    }
                } else {
                    gateway.send(thread, json("ask" to "say", "thread" to thread))
                }
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                gateway.toast("failed", error.message ?: "Couldn't send your message.")
            } finally {
                sending = false
                gateway.shotAnswered = true
            }
        }
    }

    if (gateway.shotSay != null && gateway.loaded && gateway.pageWaiting[thread] == "no") {
        LaunchedEffect(Unit) {
            if (!gateway.shotAnswered) {
                gateway.type(thread, gateway.shotSay)
                send()
            }
        }
    }
    LaunchedEffect(stopping) {
        if (stopping) {
            delay(5000)
            stopping = false
        }
    }
    val stop = if (!stoppable || sending) null else Stop(justSent || stopping) {
        stopping = true
        gateway.act(thread, "stop")
    }
    Composer(gateway, thread, prompt, column, canSend = !sending, most = 6, stop = stop, send = ::send)
}

@Composable
private fun TopBar(
    gateway: Gateway,
    card: ThreadCard,
    thread: String,
    trail: Trail,
    column: ReadingColumn,
    showSidebar: (() -> Unit)?
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val inset = column.margin - (Size.row - Size.iconAlone) / 2
    val back = if (trail.canGoBack) trail::goesBack else null
    val left = if (showSidebar == null && back == null) column.margin else inset
    Row(
        Modifier.fillMaxWidth().height(Size.bar.grown).padding(start = left, end = inset),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (back != null) IconButton("chevron-left", "Back", action = back)
        else if (showSidebar != null) ShowSidebarButton(backToThreads = true, showSidebar)
        val info = gateway.info(thread) ?: return@Row
        val parent = info.str("parent")
        val within = info.str("parent_title")
        val opensParent = parent.isNotEmpty() && within.isNotEmpty()
        val isElsewhere = opensParent && info.bool("in_another_project")
        val title = info.str("title")
        val space = info.obj("space")
        if (space != null) {
            ProjectIconView(info.obj("project_tile"))
            Spacer(Modifier.width(10.dp))
        }
        val words = if (opensParent) {
            Modifier.press { trail.open(parent) }.semantics { contentDescription = if (isElsewhere) "$title, in $within, project ${info.str("project_name")}" else "$title, in $within" }
        } else Modifier.semantics(mergeDescendants = true) { heading() }
        Column(
            Modifier.weight(1f).fillMaxHeight().then(words),
            verticalArrangement = Arrangement.spacedBy(1.dp, Alignment.CenterVertically)
        ) {
            Text(title, style = Type.barTitle, color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val syncNote = gateway.syncNote
            val hasSpaceProfile = space != null &&
                info.str("profile_name").isNotEmpty() &&
                space.bool("has_begun")
            if (syncNote?.isUpdating == false) {
                FirstThatFits(
                    { BesideTitleLine(gateway, info, syncNote, namesDevice = true, namesProfile = true) },
                    { BesideTitleLine(gateway, info, syncNote, namesDevice = false, namesProfile = true) }
                )
            } else if (syncNote == null && hasSpaceProfile) {
                FirstThatFits(
                    { BesideTitleLine(gateway, info, syncNote, namesDevice = true, namesProfile = true) },
                    { BesideTitleLine(gateway, info, syncNote, namesDevice = true, namesProfile = false) }
                )
            } else {
                BesideTitleLine(gateway, info, syncNote, namesDevice = true, namesProfile = true)
            }
        }
        val spaceView = space?.str("view").orEmpty()
        if (spaceView.isNotEmpty()) {
            val isTranscript = spaceView == "transcript"
            IconButton(
                if (isTranscript) "view-transcript" else "view-summary",
                "Transcript",
                isTranscript
            ) {
                focus.clearFocus()
                gateway.ask("set_conversation_view", "view" to if (isTranscript) "summary" else "transcript")
            }
        }
        val isNew = gateway.hasSomethingNew(thread)
        Box {
            IconButton("layout-grid", if (isNew) "Overview, something new" else "Overview", trail.panel != null) {
                focus.clearFocus()
                if (trail.panelPage == "list" && trail.panel != null) trail.closePanel() else trail.lists()
            }
            if (isNew) Dot(look.news, Modifier.align(Alignment.TopEnd).padding(top = 8.dp, end = 8.dp))
        }
        Box(Modifier.onGloballyPositioned { card.button = it.boundsInRoot() }.getsFocusBackFrom(card.isOpen)) {
            IconButton("ellipsis", "More", card.isOpen) {
                focus.clearFocus()
                card.open(thread)
            }
        }
    }
}

@Composable
private fun BesideProject(tile: JSONObject?, fallbackIcon: String, words: String) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
        if (tile != null) {
            ProjectIconView(tile, 14.dp)
        } else {
            Icon(fallbackIcon, 12.dp, look.faint)
        }
        Text(words, style = Type.besideTitle, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun BesideTitleLine(
    gateway: Gateway,
    info: JSONObject,
    syncNote: SyncNote?,
    namesDevice: Boolean,
    namesProfile: Boolean
) {
    val within = info.str("parent_title")
    val opensParent = info.str("parent").isNotEmpty() && within.isNotEmpty()
    val isElsewhere = opensParent && info.bool("in_another_project")
    val space = info.obj("space")
    val pr = info.obj("pr")
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f, fill = false)) {
            if (space != null) {
                val deviceName = space.str("device_name").ifEmpty { info.str("worker_name") }
                val deviceIcon = space.str("device_icon").ifEmpty { info.str("worker_icon") }
                val online = if (!space.isNull("online")) space.bool("online") else info.bool("online")
                val deviceState = space.str("device_state").ifEmpty { info.str("worker_state") }
                val label = if (online) deviceName else "$deviceName, ${deviceState.lowercase()}"
                BesideTitle(deviceIcon, label)
            } else if (opensParent) Within(within) else BesideProject(
                info.obj("project_tile"),
                info.str("project_icon"),
                info.str("project_name")
            )
        }
        if (isElsewhere) {
            Box(Modifier.weight(1f, fill = false)) {
                BesideProject(
                    info.obj("project_tile"),
                    info.str("project_icon"),
                    info.str("project_name")
                )
            }
        }
        val profileName = info.str("profile_name")
        val hasProfile = profileName.isNotEmpty() && (space == null || space.bool("has_begun"))
        val profile = @Composable {
            BesideTitle(
                info.str("profile_icon"),
                profileName.takeIf { namesProfile && !isElsewhere },
                spokenName = profileName
            )
        }
        if (syncNote != null) {
            Box(contentAlignment = Alignment.CenterStart) {
                if (syncNote.isUpdating && hasProfile) Box(Modifier.alpha(0f).clearAndSetSemantics {}) { profile() }
                SyncNoteLabel(syncNote)
            }
        } else if (hasProfile) {
            profile()
        }
        if (space == null && (gateway.state.optInt("workers") > 1 || !info.bool("online"))) {
            val name = info.str("worker_name")
            val device = if (info.bool("online")) name else "$name, ${info.str("worker_state").lowercase()}"
            BesideTitle(info.str("worker_icon"), device.takeIf { namesDevice && !isElsewhere })
        }
        if (pr != null) PullRequestNumber(pr)
    }
}

@Composable
private fun FirstThatFits(vararg candidates: @Composable () -> Unit) {
    SubcomposeLayout { constraints ->
        val fitting = candidates.indices.firstNotNullOf { at ->
            val measurables = subcompose(at, candidates[at])
            val isLast = at == candidates.lastIndex
            measurables.takeIf { isLast || it.sumOf { part -> part.maxIntrinsicWidth(constraints.maxHeight) } <= constraints.maxWidth }
        }
        val placed = fitting.map { it.measure(constraints.copy(minWidth = 0, minHeight = 0)) }
        layout(placed.maxOfOrNull { it.width } ?: 0, placed.maxOfOrNull { it.height } ?: 0) {
            placed.forEach { it.place(0, 0) }
        }
    }
}

@Composable
private fun BesideTitle(icon: String, words: String?, spokenName: String? = null) {
    val look = LocalLook.current
    val described = if (words == null && !spokenName.isNullOrEmpty()) {
        Modifier.semantics(mergeDescendants = true) { contentDescription = spokenName }
    } else Modifier
    Row(described, horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(icon, 12.dp, look.faint)
        if (words != null) Text(words, style = Type.besideTitle, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun PullRequestNumber(pr: JSONObject) {
    Row(
        Modifier.clearAndSetSemantics { contentDescription = pr.str("says") },
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        PullRequestIcon(pr)
        Text(
            pr.str("words"), style = Type.besideTitle.copy(fontFeatureSettings = "tnum"),
            color = LocalLook.current.quiet, maxLines = 1
        )
    }
}

@Composable
private fun Cover(words: String?) {
    val look = LocalLook.current
    Box(
        Modifier.fillMaxSize().background(look.ink).pointerInput(Unit) { detectTapGestures {} },
        contentAlignment = Alignment.Center
    ) {
        if (words != null) {
            Text(
                words, Modifier.widthIn(max = 440.dp).padding(horizontal = 32.dp),
                style = Type.reading, color = look.quiet, textAlign = TextAlign.Center
            )
        }
    }
}

@Composable
private fun UsageLine(words: String, column: ReadingColumn, action: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row).press(action = action).padding(horizontal = column.margin),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon("gauge")
        Text(words, style = Type.control, color = LocalLook.current.quiet)
    }
}

@Composable
private fun StartsWith(
    gateway: Gateway, card: ThreadCard, thread: String, info: JSONObject, space: JSONObject, column: ReadingColumn
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val notice = space.str("notice")
    if (notice.isNotEmpty()) Text(
        notice, Modifier.fillMaxWidth().padding(horizontal = column.margin, vertical = 6.dp),
        style = Type.control, color = look.quiet
    )
    val profile = info.str("profile_name")
    if (profile.isEmpty()) return
    val models = gateway.models.obj(thread)
    val model = models?.str("says") ?: info.str("model_name")
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row).press {
            focus.clearFocus()
            card.open(thread)
            if (models != null) models.obj("turns_on")?.let { card.turnsOn = it } ?: card.go(models.str("name"))
        }.semantics { onClick("Change its profile and model", null) }.padding(horizontal = column.margin),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(info.str("profile_icon").ifEmpty { "cpu" })
        Text(
            listOf(profile, model).filter { it.isNotEmpty() }.joinToString(" · "), Modifier.weight(1f, fill = false),
            style = Type.control, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        Icon("chevron-down", 14.dp, look.faint)
    }
}

@Composable
internal fun UnavailableBar(words: String, column: ReadingColumn, icon: String? = Icons.offline) {
    ThreadBar(column) {
        if (icon != null) Icon(icon)
        Text(words, Modifier.weight(1f), style = Type.control, color = LocalLook.current.text)
    }
    Spacer(Modifier.height(column.besideGround))
}

@Composable
private fun NextBar(title: String, column: ReadingColumn, action: () -> Unit) {
    val look = LocalLook.current
    ThreadBar(column, action) {
        StateMark("needs_you")
        Text("Next", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
        Text(
            title, Modifier.weight(1f), style = Type.control, color = look.quiet,
            maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        Icon("arrow-right")
    }
}
