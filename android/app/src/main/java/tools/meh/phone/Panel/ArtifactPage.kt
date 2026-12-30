package tools.meh.phone

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.util.Base64
import android.view.ViewGroup
import android.widget.FrameLayout
import java.io.ByteArrayOutputStream
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

const val ARTIFACT = "artifact"
private val keepsArtifactHostFor = 60.seconds

data class ArtifactOrigin(val artifact: String, val name: String)

class ArtifactPageController(private val gateway: Gateway) {
    var state by mutableStateOf<JSONObject?>(null)
        private set
    var confirmation by mutableStateOf<JSONObject?>(null)
        private set
    var recreations by mutableIntStateOf(0)
        private set
    private var page: WebPage? = null
    private var closing: Job? = null

    fun handle(event: JSONObject) {
        when (event.str("heard")) {
            "artifact" -> {
                state = if (event.bool("open")) event else null
            }
            "reload_page" -> page?.reload() ?: run { recreations += 1 }
            "recreate_artifact_web" -> {
                closing?.cancel()
                page?.release()
                page = null
                recreations += 1
            }
            "snapshot_artifact" -> {
                val evalId = event.str("eval_id")
                if (evalId.isNotEmpty()) captureSnapshot(evalId)
            }
            "confirm_artifact_action" -> confirmation = event.takeUnless { it.isNull("question") }
        }
    }

    fun answer(asked: JSONObject, yes: Boolean) {
        confirmation = null
        gateway.ask("answer_artifact_confirmation", "number" to asked.getLong("number"), "yes" to yes)
    }

    private fun captureSnapshot(evalId: String) {
        val view = page
        if (view == null || view.width <= 0 || view.height <= 0) {
            gateway.ask("artifact_snapshot", "eval_id" to evalId, "error" to "artifact webview is not ready for screenshot")
            return
        }
        val maxBytes = 512 * 1024
        val maxDim = max(view.width, view.height).toFloat()
        var scale = min(1f, 1280f / maxDim)
        var encoded: String? = null
        for (attempt in 0 until 5) {
            val w = max(1, (view.width * scale).roundToInt())
            val h = max(1, (view.height * scale).roundToInt())
            val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
            try {
                val canvas = Canvas(bmp)
                canvas.scale(scale, scale)
                view.draw(canvas)
                val out = ByteArrayOutputStream()
                bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
                val bytes = out.toByteArray()
                if (bytes.size <= maxBytes) {
                    encoded = Base64.encodeToString(bytes, Base64.NO_WRAP)
                    break
                }
            } finally {
                bmp.recycle()
            }
            scale *= 0.75f
        }
        if (encoded != null) {
            gateway.ask("artifact_snapshot", "eval_id" to evalId, "png_base64" to encoded)
        } else {
            gateway.ask("artifact_snapshot", "eval_id" to evalId, "error" to "artifact screenshot exceeds maximum size")
        }
    }

    fun open(thread: String?, artifactId: String) {
        if (thread != null) {
            gateway.ask("open_artifact", "thread" to thread, "artifact" to artifactId)
        } else {
            gateway.ask("open_artifact", "artifact" to artifactId)
        }
    }

    fun pin(artifactId: String, pinned: Boolean) {
        gateway.ask("pin_artifact", "artifact" to artifactId, "pinned" to pinned)
    }

    fun closePanel() {
        gateway.ask("close_artifact")
        state = null
    }

    fun setVisible(on: Boolean) {
        gateway.ask("artifact_visible", "on" to on)
    }

    fun resolveConflict(retryMine: Boolean) {
        gateway.ask("artifact_resolve_conflict", "retry_mine" to retryMine)
    }

    fun reload() {
        gateway.ask("artifact_reload")
    }

    fun stopEval() {
        gateway.ask("artifact_stop_eval")
    }

    fun resumeEval() {
        gateway.ask("artifact_resume_eval")
    }

    fun manage(
        action: String,
        version: Int? = null,
        expectedVersion: Int? = null,
        scopeKind: String? = null,
        scopeId: String? = null
    ) {
        val pairs = mutableListOf<Pair<String, Any?>>("action" to action)
        if (version != null) pairs.add("version" to version)
        if (expectedVersion != null) pairs.add("expected_version" to expectedVersion)
        if (scopeKind != null) pairs.add("scope_kind" to scopeKind)
        if (scopeId != null) pairs.add("scope_id" to scopeId)
        gateway.ask("artifact_manage", *pairs.toTypedArray())
    }

    fun attach(container: ViewGroup): WebPage {
        closing?.cancel()
        val its = page?.takeIf { it.context === container.context }
            ?: WebPage(container.context, gateway, ARTIFACT, "Artifact", {}, ::crashed).also { page?.release(); page = it }
        (its.parent as? ViewGroup)?.removeView(its)
        setVisible(true)
        return its
    }

    private fun crashed() {
        val its = page ?: return
        page = null
        closing?.cancel()
        if (its.parent == null) gateway.scope.launch { its.release() }
    }

    fun detach(container: ViewGroup, its: WebPage) {
        if (its.parent !== container) return
        container.removeView(its)
        if (its !== page) return its.release()
        setVisible(false)
        its.isSeen(false)
        closing = gateway.scope.launch {
            delay(keepsArtifactHostFor)
            its.release()
            page = null
        }
    }

    fun disconnect() {
        closing?.cancel()
        state = null
        page?.release()
        page = null
    }
}

@SuppressLint("ViewConstructor")
private class ArtifactPageContainer(context: Context, val controller: ArtifactPageController) : FrameLayout(context) {
    val page = controller.attach(this).also { addView(it) }

    fun detach() = controller.detach(this, page)
}

@Composable
fun ArtifactWebView(gateway: Gateway, isSeen: Boolean) {
    val look = LocalLook.current
    val state by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val isInFront = state.isAtLeast(Lifecycle.State.STARTED)
    LaunchedEffect(isSeen, isInFront, gateway.artifact.recreations) {
        gateway.artifact.setVisible(isSeen && isInFront)
    }
    key(gateway.artifact.recreations) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { ArtifactPageContainer(it, gateway.artifact) },
            update = {
                it.page.setBackgroundColor(look.ink.toArgb())
                it.page.isSeen(isSeen && isInFront)
            },
            onRelease = { it.detach() }
        )
    }
}

@Composable
fun ArtifactPage(
    gateway: Gateway,
    thread: String?,
    artifactId: String,
    initialName: String,
    header: AroundPanel,
    onStartThread: ((String?) -> Unit)? = null
) {
    val look = LocalLook.current
    var menuOpen by remember { mutableStateOf(false) }
    var showPinPromote by remember { mutableStateOf(false) }

    DisposableEffect(thread, artifactId) {
        gateway.artifact.open(thread, artifactId)
        onDispose { gateway.artifact.closePanel() }
    }

    val current = gateway.artifact.state?.takeIf { it.str("artifact") == artifactId }
    val title = current?.str("name")?.ifEmpty { null } ?: initialName.ifEmpty { "Artifact" }
    val subtitle = current?.str("scope_label").orEmpty()
    val pinned = current?.bool("pinned") == true
    val archived = current?.bool("archived") == true
    val deleted = current?.bool("deleted") == true
    val loading = current == null || current.bool("loading")
    val error = current?.str("error")?.ifEmpty { null }
    val inspecting = current?.bool("inspecting") == true
    val inspectingAgent = current?.str("inspecting_agent")?.ifEmpty { null }
    val evalPaused = current?.bool("eval_paused") == true
    val conflict = current?.obj("conflict")
    val version = current?.optInt("version", 0) ?: 0
    val promote = current?.obj("promote")
    val isThreadScoped = current?.bool("is_thread_scoped") == true
    val pinPromoteOptions = current?.rows("pin_promote_options").orEmpty()

    Column(Modifier.fillMaxSize().background(look.ink)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) {
                PanelHeader(header, title, subtitle)
            }
            if (thread == null && !deleted && onStartThread != null) {
                Box(Modifier.padding(end = 4.dp)) {
                    PlainButton("Start a thread") {
                        onStartThread(current?.str("project")?.ifEmpty { null })
                    }
                }
            }
            if (current != null && !deleted) {
                Box(Modifier.padding(end = 6.dp)) {
                    IconButton("ellipsis", "Artifact actions") { menuOpen = true }
                    DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                        if (version > 1) {
                            DropdownMenuItem(
                                text = { Text("Restore version ${version - 1}", style = Type.control, color = look.text) },
                                onClick = {
                                    menuOpen = false
                                    gateway.artifact.manage("restore_version", version = version - 1, expectedVersion = version)
                                }
                            )
                        }
                        if (promote != null) {
                            DropdownMenuItem(
                                text = { Text(promote.str("label"), style = Type.control, color = look.text) },
                                onClick = {
                                    menuOpen = false
                                    gateway.artifact.manage(
                                        "promote",
                                        scopeKind = promote.str("scope_kind"),
                                        scopeId = promote.str("scope_id")
                                    )
                                }
                            )
                        }
                        if (pinned || !isThreadScoped || pinPromoteOptions.isNotEmpty()) {
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        if (pinned) "Unpin from sidebar" else "Pin to sidebar",
                                        style = Type.control,
                                        color = look.text
                                    )
                                },
                                onClick = {
                                    menuOpen = false
                                    if (pinned || !isThreadScoped) {
                                        gateway.artifact.pin(artifactId, !pinned)
                                    } else {
                                        showPinPromote = true
                                    }
                                }
                            )
                        }
                        DropdownMenuItem(
                            text = { Text("Reload", style = Type.control, color = look.text) },
                            onClick = {
                                menuOpen = false
                                gateway.artifact.reload()
                            }
                        )
                        DropdownMenuItem(
                            text = {
                                Text(
                                    if (evalPaused) "Resume inspection" else "Pause inspection",
                                    style = Type.control,
                                    color = look.text
                                )
                            },
                            onClick = {
                                menuOpen = false
                                if (evalPaused) gateway.artifact.resumeEval() else gateway.artifact.stopEval()
                            }
                        )
                        DropdownMenuItem(
                            text = {
                                Text(
                                    if (archived) "Restore artifact" else "Archive",
                                    style = Type.control,
                                    color = look.text
                                )
                            },
                            onClick = {
                                menuOpen = false
                                gateway.artifact.manage(if (archived) "restore_archived" else "archive")
                            }
                        )
                    }
                }
            }
        }

        if (inspecting) {
            val label = if (inspectingAgent != null) "$inspectingAgent inspecting" else "Agent inspecting"
            ArtifactBanner(label) {
                PlainButton("Stop") { gateway.artifact.stopEval() }
            }
        } else if (evalPaused) {
            ArtifactBanner("Inspection paused") {
                PlainButton("Resume") { gateway.artifact.resumeEval() }
            }
        }

        if (archived) {
            ArtifactBanner("Archived artifact") {
                PlainButton("Restore") { gateway.artifact.manage("restore_archived") }
            }
        } else if (conflict != null) {
            val schemaMismatch = conflict.bool("schema_mismatch")
            ArtifactBanner(if (schemaMismatch) "Updated to a newer structure" else "Updated elsewhere") {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    PlainButton("Use latest") { gateway.artifact.resolveConflict(false) }
                    if (!schemaMismatch) {
                        PlainButton("Retry mine") { gateway.artifact.resolveConflict(true) }
                    }
                }
            }
        }

        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            when {
                deleted -> Text("This artifact was deleted", style = Type.control, color = look.quiet)
                error != null -> Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier.padding(24.dp)
                ) {
                    FailedLine(error)
                    PlainButton("Retry") { gateway.artifact.reload() }
                }
                else -> {
                    ArtifactWebView(gateway, isSeen = true)
                    if (loading) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(24.dp),
                            color = look.quiet,
                            strokeWidth = 2.dp
                        )
                    }
                }
            }
        }
    }

    if (showPinPromote && pinPromoteOptions.isNotEmpty()) {
        AlertDialog(
            onDismissRequest = { showPinPromote = false },
            containerColor = look.pop,
            titleContentColor = look.text,
            textContentColor = look.quiet,
            title = { Text("Promote before pinning?", style = Type.control, color = look.text) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        "Thread artifacts stay inside one thread. Promote “$title” to keep it in the sidebar.",
                        style = Type.note,
                        color = look.quiet
                    )
                    for (opt in pinPromoteOptions) {
                        TextButton(
                            onClick = {
                                showPinPromote = false
                                gateway.artifact.manage(
                                    "promote_and_pin",
                                    scopeKind = opt.str("scope_kind"),
                                    scopeId = opt.str("scope_id")
                                )
                            }
                        ) {
                            Text(opt.str("label"), color = look.text)
                        }
                    }
                }
            },
            confirmButton = {},
            dismissButton = {
                TextButton(onClick = { showPinPromote = false }) {
                    Text("Cancel", color = look.quiet)
                }
            }
        )
    }

    gateway.artifact.confirmation?.let { asked ->
        AlertDialog(
            onDismissRequest = { gateway.artifact.answer(asked, false) },
            containerColor = look.pop,
            titleContentColor = look.text,
            textContentColor = look.quiet,
            text = { Text(asked.str("question"), style = Type.control, color = look.text) },
            confirmButton = {
                TextButton(onClick = { gateway.artifact.answer(asked, true) }) {
                    Text(asked.str("button").ifEmpty { "Open link" }, color = look.text)
                }
            },
            dismissButton = {
                TextButton(onClick = { gateway.artifact.answer(asked, false) }) {
                    Text("Cancel", color = look.quiet)
                }
            }
        )
    }
}

@Composable
private fun ArtifactBanner(label: String, actions: @Composable () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().background(look.raise).padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Text(
            label,
            Modifier.weight(1f),
            style = Type.note,
            color = look.text,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis
        )
        actions()
    }
}
