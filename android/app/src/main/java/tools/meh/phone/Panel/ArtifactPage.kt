package tools.meh.phone

import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipboardManager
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
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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
    var sourceFiles by mutableStateOf<List<JSONObject>>(emptyList())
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
            "artifact_source" -> {
                sourceFiles = event.rows("files")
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

    fun rename(artifactId: String, name: String) {
        gateway.ask("rename_artifact", "artifact" to artifactId, "name" to name)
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
        expectedStateRev: Int? = null,
        scopeKind: String? = null,
        scopeId: String? = null
    ) {
        val pairs = mutableListOf<Pair<String, Any?>>("action" to action)
        if (version != null) pairs.add("version" to version)
        if (expectedVersion != null) pairs.add("expected_version" to expectedVersion)
        if (expectedStateRev != null) pairs.add("expected_state_rev" to expectedStateRev)
        if (scopeKind != null) pairs.add("scope_kind" to scopeKind)
        if (scopeId != null) pairs.add("scope_id" to scopeId)
        gateway.ask("artifact_manage", *pairs.toTypedArray())
    }

    fun listVersions() {
        gateway.ask("artifact_list_versions")
    }

    fun previewVersion(version: Int?) {
        if (version != null) {
            gateway.ask("artifact_preview_version", "version" to version)
        } else {
            gateway.ask("artifact_preview_version")
        }
    }

    fun readSource() {
        gateway.ask("artifact_read_source")
    }

    fun exportHtml(includeState: Boolean) {
        gateway.ask("artifact_export_html", "include_state" to includeState)
    }

    fun deleteActive() {
        gateway.ask("artifact_delete")
    }

    fun compose(thread: String?, artifactId: String, name: String, text: String? = null) {
        gateway.keepDrafts()
        val pairs = mutableListOf<Pair<String, Any?>>(
            "artifact" to artifactId,
            "name" to name,
            "attaching_new" to gateway.isArriving("new"),
            "attaching_thread" to (thread != null && gateway.isArriving(thread))
        )
        if (thread != null) pairs.add("thread" to thread)
        if (text != null) pairs.add("text" to text)
        gateway.ask("artifact_compose", *pairs.toTypedArray())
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
    onOpenThread: ((String) -> Unit)? = null
) {
    val look = LocalLook.current
    val context = LocalContext.current
    var menuOpen by remember { mutableStateOf(false) }
    var moveSubmenu by remember { mutableStateOf(false) }
    var showPinPromote by remember { mutableStateOf(false) }
    var showErrorDetails by remember { mutableStateOf(false) }
    var showHistory by remember { mutableStateOf(false) }
    var showSource by remember { mutableStateOf(false) }
    var openExtension by remember { mutableStateOf<JSONObject?>(null) }
    var selectedSourceFile by remember { mutableStateOf<String?>(null) }
    var showExportDialog by remember { mutableStateOf(false) }
    var exportIncludeState by remember { mutableStateOf(false) }
    var showDeleteConfirm by remember(artifactId) { mutableStateOf(false) }
    var showRename by remember(artifactId) { mutableStateOf(false) }
    var restoreCandidate by remember { mutableStateOf<JSONObject?>(null) }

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
    val updating = current?.bool("updating") == true
    val error = current?.str("error")?.ifEmpty { null }
    val diagnostics = current?.rows("diagnostics").orEmpty()
    val fixPrompt = current?.str("fix_prompt").orEmpty()
    val inspecting = current?.bool("inspecting") == true
    val inspectingAgent = current?.str("inspecting_agent")?.ifEmpty { null }
    val evalPaused = current?.bool("eval_paused") == true
    val conflict = current?.obj("conflict")
    val version = current?.optInt("version", 0) ?: 0
    val currentSchemaVersion = current?.optInt("state_schema_version", 1) ?: 1
    val currentStateRev = current?.optInt("state_rev", 0) ?: 0
    val parentThread = current?.obj("parent_thread")
    val moveTargets = current?.rows("move_targets").orEmpty()
    val isThreadScoped = current?.bool("is_thread_scoped") == true
    val pinPromoteOptions = current?.rows("pin_promote_options").orEmpty()
    val versions = current?.rows("versions").orEmpty()
    val versionsLoading = current?.bool("versions_loading") == true
    val versionsError = current?.str("versions_error")?.ifEmpty { null }
    val preview = current?.obj("preview")
    val extensions = current?.rows("extensions").orEmpty()
    val activeExt = activeToneExtension(extensions)

    Column(Modifier.fillMaxSize().background(look.ink)) {
        PanelHeader(header, title, subtitle) {
            if (updating) {
                Text(
                    "Updating",
                    Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .background(look.raise)
                        .padding(horizontal = 8.dp, vertical = 3.dp),
                    style = Type.note,
                    color = look.quiet
                )
            }
            if (current != null && !deleted) {
                if (activeExt != null) {
                    val extSays = activeExt.str("says").ifEmpty { activeExt.str("name") }
                    val dotTone = when (activeExt.str("tone")) {
                        "bad" -> "bad"
                        "warn" -> "warn"
                        else -> ""
                    }
                    IconButton(
                        icon = activeExt.str("icon").ifEmpty { "globe" },
                        name = extSays,
                        unreadTone = dotTone,
                        cutout = look.ink
                    ) {
                        openExtension = activeExt
                    }
                }
                Box {
                    IconButton("ellipsis", "Artifact actions") {
                        moveSubmenu = false
                        menuOpen = true
                    }
                    DropdownMenu(
                        expanded = menuOpen,
                        onDismissRequest = {
                            menuOpen = false
                            moveSubmenu = false
                        }
                    ) {
                        if (moveSubmenu && moveTargets.size >= 2) {
                            DropdownMenuItem(
                                text = {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                                    ) {
                                        Icon("chevron-left", 14.dp, look.quiet)
                                        Text("Move to", style = Type.control, color = look.quiet)
                                    }
                                },
                                onClick = { moveSubmenu = false }
                            )
                            moveTargets.forEach { dest ->
                                DropdownMenuItem(
                                    text = { Text(dest.str("name"), style = Type.control, color = look.text) },
                                    onClick = {
                                        menuOpen = false
                                        moveSubmenu = false
                                        gateway.artifact.manage(
                                            "promote",
                                            scopeKind = dest.str("scope_kind"),
                                            scopeId = dest.str("scope_id")
                                        )
                                    }
                                )
                            }
                        } else {
                            if (gateway.canOperate) {
                                DropdownMenuItem(
                                    text = { Text("Ask", style = Type.control, color = look.text) },
                                    onClick = {
                                        menuOpen = false
                                        gateway.artifact.compose(thread, artifactId, title)
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text("Rename", style = Type.control, color = look.text) },
                                    onClick = {
                                        menuOpen = false
                                        showRename = true
                                    }
                                )
                            }
                            if (thread == null && parentThread != null && onOpenThread != null) {
                                val parentId = parentThread.str("thread")
                                val parentLabel = parentThread.str("label")
                                if (parentId.isNotEmpty() && parentLabel.isNotEmpty()) {
                                    DropdownMenuItem(
                                        text = { Text(parentLabel, style = Type.control, color = look.text) },
                                        onClick = {
                                            menuOpen = false
                                            onOpenThread(parentId)
                                        }
                                    )
                                }
                            }
                            extensions.forEach { ext ->
                                val extSays = ext.str("says").ifEmpty { ext.str("name") }
                                DropdownMenuItem(
                                    text = { Text(extSays, style = Type.control, color = look.text) },
                                    onClick = {
                                        menuOpen = false
                                        openExtension = ext
                                    }
                                )
                            }
                            if (pinned || (!archived && (!isThreadScoped || pinPromoteOptions.isNotEmpty()))) {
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
                            if (moveTargets.size >= 2) {
                                DropdownMenuItem(
                                    text = {
                                        Row(
                                            Modifier.fillMaxWidth(),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.SpaceBetween
                                        ) {
                                            Text("Move to", style = Type.control, color = look.text)
                                            Icon("chevron-right", 14.dp, look.quiet)
                                        }
                                    },
                                    onClick = { moveSubmenu = true }
                                )
                            } else if (moveTargets.size == 1) {
                                val dest = moveTargets[0]
                                DropdownMenuItem(
                                    text = { Text(dest.str("label"), style = Type.control, color = look.text) },
                                    onClick = {
                                        menuOpen = false
                                        gateway.artifact.manage(
                                            "promote",
                                            scopeKind = dest.str("scope_kind"),
                                            scopeId = dest.str("scope_id")
                                        )
                                    }
                                )
                            }
                            DropdownMenuItem(
                                text = { Text("Version history…", style = Type.control, color = look.text) },
                                onClick = {
                                    menuOpen = false
                                    gateway.artifact.listVersions()
                                    showHistory = true
                                }
                            )
                            DropdownMenuItem(
                                text = { Text("View source", style = Type.control, color = look.text) },
                                onClick = {
                                    menuOpen = false
                                    gateway.artifact.readSource()
                                    showSource = true
                                }
                            )
                            DropdownMenuItem(
                                text = { Text("Export HTML…", style = Type.control, color = look.text) },
                                onClick = {
                                    menuOpen = false
                                    exportIncludeState = false
                                    showExportDialog = true
                                }
                            )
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
                            DropdownMenuItem(
                                text = { Text("Delete…", style = Type.control, color = look.failed) },
                                onClick = {
                                    menuOpen = false
                                    showDeleteConfirm = true
                                }
                            )
                        }
                    }
                }
            }
        }

        if (preview != null) {
            val previewVer = preview.optInt("version", 0)
            ArtifactBanner("Previewing v$previewVer · Read-only") {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    PlainButton("Back to latest") { gateway.artifact.previewVersion(null) }
                    PlainButton("Restore…") { restoreCandidate = preview }
                }
            }
        }

        if (preview == null && diagnostics.isNotEmpty()) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .background(look.raise)
                    .padding(horizontal = 14.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Box(Modifier.size(7.dp).clip(CircleShape).background(look.failed))
                    val firstMsg = diagnostics[0].str("message")
                    Text(
                        if (diagnostics.size > 1) "$firstMsg (+${diagnostics.size - 1} more)" else firstMsg,
                        Modifier.weight(1f),
                        style = Type.note,
                        color = look.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        if (showErrorDetails) "Hide" else "Details",
                        Modifier.press { showErrorDetails = !showErrorDetails }.padding(horizontal = 4.dp),
                        style = Type.note,
                        color = look.quiet
                    )
                    if (gateway.canOperate) {
                        PlainButton("Fix") {
                            if (fixPrompt.isNotEmpty()) {
                                gateway.artifact.compose(thread, artifactId, title, fixPrompt)
                            }
                        }
                    }
                }
                if (showErrorDetails) {
                    for (diag in diagnostics) {
                        Column(
                            Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(6.dp))
                                .background(look.ink)
                                .padding(6.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                diag.str("message"),
                                style = Type.note.copy(fontFamily = FontFamily.Monospace, fontSize = 11.sp),
                                color = look.text
                            )
                            val src = diag.str("source")
                            if (src.isNotEmpty()) {
                                val line = diag.optInt("line", 0)
                                Text(
                                    if (line > 0) "$src:$line" else src,
                                    style = Type.note.copy(fontFamily = FontFamily.Monospace, fontSize = 10.5.sp),
                                    color = look.quiet
                                )
                            }
                        }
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
        DialogSheet(
            "Move before pinning?", { showPinPromote = false },
            footer = {
                DialogButtons {
                    DialogButton("Cancel", DialogWeight.Plain, Modifier.weight(1f)) { showPinPromote = false }
                }
            }
        ) {
            Text(
                "Thread artifacts stay inside one thread. Move “$title” first to pin it to the sidebar.",
                style = Type.control,
                color = look.quiet
            )
            for (opt in pinPromoteOptions) {
                DialogButton(opt.str("label"), DialogWeight.Plain, Modifier.fillMaxWidth()) {
                    showPinPromote = false
                    gateway.artifact.manage(
                        "promote_and_pin",
                        scopeKind = opt.str("scope_kind"),
                        scopeId = opt.str("scope_id")
                    )
                }
            }
        }
    }

    if (showDeleteConfirm) {
        ConfirmAction("Delete “$title”?", "Delete artifact", { showDeleteConfirm = false }, {
            showDeleteConfirm = false
            gateway.artifact.deleteActive()
        }, removes = true) {
            Text(
                "This artifact, its version history, and saved data are gone for good.",
                style = Type.control,
                color = look.quiet
            )
        }
    }

    if (showRename) {
        RenameArtifactDialog(
            initial = title,
            dismiss = { showRename = false },
            rename = { next -> gateway.artifact.rename(artifactId, next) }
        )
    }

    restoreCandidate?.let { ver ->
        val verNum = ver.optInt("version", 0)
        val verSchema = ver.optInt("state_schema_version", 1)
        val hasCheckpoint = ver.bool("has_checkpoint")
        val schemaDiffers = verSchema != currentSchemaVersion
        DialogSheet(
            "Restore version $verNum?", { restoreCandidate = null },
            footer = {
                DialogButtons {
                    DialogButton("Cancel", DialogWeight.Plain, Modifier.weight(1f)) { restoreCandidate = null }
                }
            }
        ) {
            Text(
                when {
                    schemaDiffers && !hasCheckpoint ->
                        "Version $verNum uses schema v$verSchema (current is v$currentSchemaVersion) and has no saved data checkpoint to restore."
                    schemaDiffers ->
                        "Saved data schema changed (v$verSchema → v$currentSchemaVersion), so code-only restore isn't safe."
                    hasCheckpoint ->
                        "Restore code from v$verNum (keeping your current saved data), or restore both code and saved data from its checkpoint."
                    else ->
                        "Restore code from v$verNum. Your current saved data stays as is."
                },
                style = Type.control,
                color = look.quiet
            )
            if (!schemaDiffers) {
                DialogButton("Restore code only", DialogWeight.Plain, Modifier.fillMaxWidth()) {
                    restoreCandidate = null
                    gateway.artifact.manage("restore_version", version = verNum, expectedVersion = version)
                }
            }
            if (hasCheckpoint) {
                DialogButton("Restore code & data", DialogWeight.Plain, Modifier.fillMaxWidth()) {
                    restoreCandidate = null
                    gateway.artifact.manage(
                        "restore_checkpoint",
                        version = verNum,
                        expectedVersion = version,
                        expectedStateRev = currentStateRev
                    )
                }
            }
        }
    }

    if (showHistory) {
        DialogSheet(
            "Version history", { showHistory = false }, subtitle = title,
            footer = {
                DialogButtons {
                    DialogButton("Close", DialogWeight.Plain, Modifier.weight(1f)) { showHistory = false }
                }
            }
        ) {
            when {
                versionsLoading && versions.isEmpty() -> CircularProgressIndicator(
                    modifier = Modifier.size(20.dp),
                    color = look.quiet,
                    strokeWidth = 2.dp
                )
                versionsError != null -> Text(versionsError, style = Type.note, color = look.failed)
                versions.isEmpty() -> Text("No versions recorded yet.", style = Type.note, color = look.quiet)
                else -> for (ver in versions) {
                    val verNum = ver.optInt("version", 0)
                    val isCurrent = verNum == version
                    val note = ver.str("note")
                    val meta = listOf(
                        "schema v${ver.optInt("state_schema_version", 1)}",
                        if (ver.bool("has_checkpoint")) "checkpoint" else "",
                        ver.str("when")
                    ).filter { it.isNotEmpty() }.joinToString(" · ")
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(Rounded.control))
                            .background(look.raise)
                            .padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            if (isCurrent) "v$verNum · Current" else "v$verNum",
                            style = Type.control,
                            color = look.text
                        )
                        if (note.isNotEmpty()) {
                            Text(note, style = Type.note, color = look.text)
                        }
                        Text(meta, style = Type.note, color = look.quiet)
                        if (!isCurrent) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                DialogButton("Preview", DialogWeight.Plain, Modifier.weight(1f)) {
                                    showHistory = false
                                    gateway.artifact.previewVersion(verNum)
                                }
                                DialogButton("Restore…", DialogWeight.Plain, Modifier.weight(1f)) {
                                    showHistory = false
                                    restoreCandidate = ver
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showSource) {
        val files = gateway.artifact.sourceFiles
        val active = files.firstOrNull { it.str("name") == selectedSourceFile } ?: files.firstOrNull()
        DialogSheet(
            active?.str("name") ?: "Source", { showSource = false }, subtitle = title,
            footer = {
                DialogButtons {
                    DialogButton("Close", DialogWeight.Plain, Modifier.weight(1f)) { showSource = false }
                    if (active != null) {
                        val content = active.str("content")
                        DialogButton("Copy", DialogWeight.Main, Modifier.weight(1f), content.length <= 200_000) {
                            runCatching {
                                val clip = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                                clip?.setPrimaryClip(ClipData.newPlainText(active.str("name"), content))
                            }
                        }
                    }
                }
            }
        ) {
            if (files.size > 1) {
                Row(
                    Modifier.horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    for (file in files) {
                        val fname = file.str("name")
                        val weight = if (fname == active?.str("name")) DialogWeight.Plain else DialogWeight.Quiet
                        DialogButton(fname, weight) { selectedSourceFile = fname }
                    }
                }
            }
            Text(
                active?.str("content").orEmpty().ifEmpty { "No source files loaded." },
                Modifier.fillMaxWidth().background(look.ink, RoundedCornerShape(Rounded.control)).padding(12.dp),
                style = Type.note.copy(fontFamily = FontFamily.Monospace, fontSize = 11.sp),
                color = look.text
            )
        }
    }

    if (showExportDialog) {
        ConfirmAction("Export HTML", "Export", { showExportDialog = false }, {
            showExportDialog = false
            gateway.artifact.exportHtml(exportIncludeState)
        }) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    "Exports a standalone HTML file with local assets inlined.",
                    style = Type.control,
                    color = look.quiet
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(
                        checked = exportIncludeState,
                        onCheckedChange = { exportIncludeState = it }
                    )
                    Text("Include current saved data", style = Type.control, color = look.text)
                }
            }
        }
    }

    openExtension?.let { ext ->
        ArtifactExtensionDialog(
            gateway = gateway,
            artifactId = artifactId,
            artifactName = title,
            extensionId = ext.str("extension"),
            icon = ext.str("icon").ifEmpty { "globe" },
            name = ext.str("name").ifEmpty { "Extension" },
            onDismiss = { openExtension = null }
        )
    }

    gateway.artifact.confirmation?.let { asked ->
        ConfirmAction(
            asked.str("question"), asked.str("button").ifEmpty { "Open link" },
            { gateway.artifact.answer(asked, false) }, { gateway.artifact.answer(asked, true) }
        )
    }
}

@Composable
private fun ArtifactExtensionDialog(
    gateway: Gateway,
    artifactId: String,
    artifactName: String,
    extensionId: String,
    name: String,
    icon: String,
    onDismiss: () -> Unit
) {
    val pages = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
    var looking by remember(artifactId, extensionId) {
        mutableStateOf(Looking(Where(artifact = artifactId, extension = extensionId)))
    }
    val stepBack: (() -> Unit)? = if (looking.steps.size > 1) {
        { looking = looking.back() ?: looking }
    } else {
        null
    }
    DialogSheet(
        name, onDismiss, subtitle = artifactName, badge = icon, scrolls = false, back = stepBack
    ) {
        LooksAt(
            gateway = gateway,
            looking = looking,
            pages = pages,
            change = { f -> looking = f(looking) },
            leave = onDismiss,
            back = stepBack,
            open = {},
            isDialog = true
        ) { _, _, _ -> }
    }
}

private fun activeToneExtension(items: List<JSONObject>): JSONObject? {
    for (wanted in listOf("bad", "warn", "good")) {
        items.firstOrNull { it.str("tone") == wanted }?.let { return it }
    }
    return null
}

@Composable
internal fun RenameArtifactDialog(
    initial: String,
    dismiss: () -> Unit,
    rename: (String) -> Unit
) {
    val look = LocalLook.current
    var draft by remember { mutableStateOf(initial) }
    val trimmed = draft.trim()
    val canSave = trimmed.isNotEmpty() && trimmed != initial.trim()
    fun submit() {
        if (!canSave) return
        rename(trimmed)
        dismiss()
    }
    ConfirmAction(
        title = "Rename this artifact",
        button = "Rename",
        dismiss = dismiss,
        confirm = ::submit,
        confirmEnabled = canSave
    ) {
        val focus = remember { FocusRequester() }
        BasicTextField(
            draft,
            { draft = it },
            Modifier.fillMaxWidth()
                .background(look.raise2, RoundedCornerShape(Rounded.control))
                .padding(12.dp)
                .focusRequester(focus)
                .semantics { contentDescription = "Name" },
            textStyle = Type.control.copy(color = look.text),
            singleLine = true,
            cursorBrush = SolidColor(look.text),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { submit() })
        )
        LaunchedEffect(Unit) { focus.requestFocus() }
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
