package tools.meh.phone

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.activity.result.contract.ActivityResultContracts.TakePicture
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.supervisorScope
import kotlinx.coroutines.withContext
import kotlin.coroutines.coroutineContext

private const val mostBytes = 20 * 1024 * 1024
private const val mostFailuresTold = 3
private const val cameraDenied = "meh can't use the camera. Allow it in Settings."
private val activeCameraFiles = ConcurrentHashMap.newKeySet<String>()

private val mediaExtensions = setOf(
    "png", "jpg", "jpeg", "webp", "gif", "heic", "heif",
    "mp4", "m4v", "mov", "webm", "3gp", "mkv"
)

private fun isMediaFile(name: String): Boolean {
    val ext = name.substringAfterLast('.', "").lowercase()
    return ext in mediaExtensions
}

private fun small(source: ImageDecoder.Source, side: Int): Bitmap {
    return ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
        val width = info.size.width
        val height = info.size.height
        val longest = maxOf(width, height)
        if (longest > side) {
            val scale = side.toDouble() / longest
            decoder.setTargetSize((width * scale).toInt().coerceAtLeast(1), (height * scale).toInt().coerceAtLeast(1))
        }
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }
}

private fun decodeThumbnail(path: String): Bitmap? {
    val file = File(path)
    runCatching { return small(ImageDecoder.createSource(file), 120) }
    return runCatching {
        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(path)
            retriever.getScaledFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, 120, 120)
                ?: retriever.frameAtTime
        } finally {
            retriever.release()
        }
    }.getOrNull()
}

private data class Brought(val name: String, val file: File)

private data class PickedMeta(val title: String, val isMedia: Boolean, val jpeg: Boolean)

private fun ContentResolver.inspectAttachment(uri: Uri, media: Boolean): PickedMeta {
    require(uri.scheme == ContentResolver.SCHEME_CONTENT)
    val mime = getType(uri).orEmpty()
    val isVideo = mime.startsWith("video/")
    val fallback = when {
        isVideo && mime == "video/quicktime" -> "video.mov"
        isVideo -> "video.mp4"
        media -> "photo.jpg"
        else -> "attachment"
    }
    val name = query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
        if (it.moveToFirst()) it.getString(0) else null
    } ?: fallback
    val jpeg = (media && !isVideo) || name.endsWith(".heic", ignoreCase = true)
    val title = when {
        media && !isVideo -> "photo.jpg"
        jpeg -> name.substringBeforeLast('.') + ".jpg"
        else -> name
    }
    val isMedia = media || mime.startsWith("image/") || isVideo || isMediaFile(title)
    return PickedMeta(title, isMedia, jpeg)
}

private suspend fun ContentResolver.attachment(uri: Uri, meta: PickedMeta, cache: File): Brought {
    coroutineContext.ensureActive()
    if (meta.jpeg) {
        val file = small(ImageDecoder.createSource(this, uri), 2048).asJpeg(cache)
        if (!coroutineContext.isActive) {
            file.delete()
            coroutineContext.ensureActive()
        }
        return Brought(meta.title, file)
    }
    val file = File.createTempFile("attached-", null, cache)
    try {
        file.outputStream().use { output ->
            checkNotNull(openInputStream(uri)).use { input ->
                var size = 0
                val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
                while (true) {
                    coroutineContext.ensureActive()
                    val read = input.read(buffer)
                    if (read < 0) break
                    size += read
                    if (size > mostBytes) error("Couldn't attach ${meta.title}. The limit is 20 MB.")
                    output.write(buffer, 0, read)
                }
            }
        }
        if (!coroutineContext.isActive) {
            file.delete()
            coroutineContext.ensureActive()
        }
    } catch (error: Exception) {
        file.delete()
        throw error
    }
    return Brought(meta.title, file)
}

private fun Gateway.attach(draft: String, uris: List<Uri>, pictures: Boolean) {
    if (uris.isEmpty()) return
    val epoch = gatewayEpoch
    val (version, queued) = beginPending(
        draft,
        uris.map { (if (pictures) "photo.jpg" else "attachment") to pictures }
    )
    scope.launch {
        val metas = withContext(Dispatchers.IO) {
            uris.map { uri ->
                runCatching { context.contentResolver.inspectAttachment(uri, pictures) }.getOrNull()
            }
        }
        for ((pending, meta) in queued.zip(metas)) {
            if (meta != null && isPending(draft, pending.id)) {
                updatePending(draft, pending.id, name = meta.title, isMedia = meta.isMedia)
            }
        }
        val failures = linkedSetOf<String>()
        for ((index, pair) in queued.zip(uris).withIndex()) {
            val (pending, uri) = pair
            if (!isPending(draft, pending.id)) continue
            try {
                val brought = supervisorScope {
                    val worker = async(Dispatchers.IO) {
                        val meta = metas[index] ?: context.contentResolver.inspectAttachment(uri, pictures)
                        context.contentResolver.attachment(uri, meta, context.cacheDir)
                    }
                    setPendingCancel(draft, pending.id) { worker.cancel() }
                    worker.await()
                }
                if (!isPending(draft, pending.id)) {
                    brought.file.delete()
                    continue
                }
                val attachedId = attach(draft, brought.name, brought.file, version)
                if (attachedId != null && !isPending(draft, pending.id)) {
                    detach(draft, attachedId)
                }
            } catch (_: CancellationException) {
                Unit
            } catch (error: Exception) {
                if (isPending(draft, pending.id)) {
                    val message = error.message?.takeIf { it.startsWith("Couldn't") } ?: "Couldn't read that file."
                    if (failures.add(message) && failures.size <= mostFailuresTold && gatewayEpoch == epoch) {
                        toast("failed", message)
                    }
                }
            } finally {
                finishPending(draft, pending.id)
            }
        }
    }
}

private fun Gateway.attachPhoto(draft: String, captured: File) {
    val epoch = gatewayEpoch
    activeCameraFiles.add(captured.path)
    val (version, queued) = beginPending(draft, listOf("photo.jpg" to true))
    val pending = queued.first()
    scope.launch {
        try {
            val jpeg = try {
                supervisorScope {
                    val worker = async(Dispatchers.IO) {
                        try {
                            val out = small(ImageDecoder.createSource(captured), 2048).asJpeg(context.cacheDir)
                            if (!isActive) {
                                out.delete()
                                ensureActive()
                            }
                            out
                        } finally {
                            captured.delete()
                            activeCameraFiles.remove(captured.path)
                        }
                    }
                    setPendingCancel(draft, pending.id) { worker.cancel() }
                    worker.await()
                }
            } catch (_: CancellationException) {
                return@launch
            } catch (_: Exception) {
                if (isPending(draft, pending.id) && gatewayEpoch == epoch) {
                    toast("failed", "Couldn't read that photo.")
                }
                return@launch
            }
            if (!isPending(draft, pending.id)) {
                jpeg.delete()
                return@launch
            }
            try {
                val attachedId = attach(draft, "photo.jpg", jpeg, version)
                if (attachedId != null && !isPending(draft, pending.id)) {
                    detach(draft, attachedId)
                }
            } catch (_: CancellationException) {
                Unit
            } catch (error: Exception) {
                if (isPending(draft, pending.id) && gatewayEpoch == epoch) {
                    val message = error.message?.takeIf { it.isNotBlank() } ?: "Couldn't attach that photo."
                    toast("failed", message)
                }
            }
        } finally {
            finishPending(draft, pending.id)
            if (activeCameraFiles.contains(captured.path)) {
                withContext(NonCancellable + Dispatchers.IO) {
                    captured.delete()
                    activeCameraFiles.remove(captured.path)
                }
            }
        }
    }
}

@Composable
fun AttachButton(gateway: Gateway, draft: String) {
    val context = LocalContext.current
    val uiScope = rememberCoroutineScope()
    val hasCamera = remember(context) { context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) }
    var expanded by remember { mutableStateOf(false) }
    var launchingCamera by remember { mutableStateOf(false) }
    var pendingPhoto by rememberSaveable { mutableStateOf<String?>(null) }
    var pendingDraft by rememberSaveable { mutableStateOf<String?>(null) }
    val takePhoto = rememberLauncherForActivityResult(TakePicture()) { taken ->
        val path = pendingPhoto ?: return@rememberLauncherForActivityResult
        val targetDraft = pendingDraft ?: draft
        pendingPhoto = null
        pendingDraft = null
        val file = File(path)
        if (taken) {
            gateway.attachPhoto(targetDraft, file)
        } else {
            gateway.scope.launch(Dispatchers.IO) { file.delete() }
        }
    }
    fun launchCamera() {
        if (launchingCamera) return
        launchingCamera = true
        val targetDraft = draft
        uiScope.launch {
            val prepared = try {
                withContext(Dispatchers.IO) {
                    val dir = File(context.cacheDir, "camera").apply { mkdirs() }
                    dir.listFiles()?.forEach { old -> if (old.path !in activeCameraFiles) old.delete() }
                    val file = File.createTempFile("camera-", ".jpg", dir)
                    val uri = FileProvider.getUriForFile(context, "${context.packageName}.copies", file)
                    file to uri
                }
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                gateway.toast("failed", "Couldn't open the camera.")
                null
            } finally {
                launchingCamera = false
            } ?: return@launch
            val (file, uri) = prepared
            try {
                pendingPhoto = file.path
                pendingDraft = targetDraft
                takePhoto.launch(uri)
            } catch (_: SecurityException) {
                pendingPhoto = null
                pendingDraft = null
                gateway.scope.launch(Dispatchers.IO) { file.delete() }
                gateway.toast("cant", cameraDenied)
            } catch (_: ActivityNotFoundException) {
                pendingPhoto = null
                pendingDraft = null
                gateway.scope.launch(Dispatchers.IO) { file.delete() }
                gateway.toast("failed", "Couldn't open the camera.")
            } catch (_: Exception) {
                pendingPhoto = null
                pendingDraft = null
                gateway.scope.launch(Dispatchers.IO) { file.delete() }
                gateway.toast("failed", "Couldn't open the camera.")
            }
        }
    }
    val cameraPermission = rememberLauncherForActivityResult(RequestPermission()) { allowed ->
        if (allowed) launchCamera() else gateway.toast("cant", cameraDenied)
    }
    val photos = rememberLauncherForActivityResult(PickMultipleVisualMedia()) { gateway.attach(draft, it, true) }
    val files = rememberLauncherForActivityResult(OpenMultipleDocuments()) { gateway.attach(draft, it, false) }
    Box {
        IconButton("paperclip", "Attach files") { expanded = true }
        Menu(expanded, { expanded = false }, 180.dp) {
            if (hasCamera) {
                MenuChoice("Camera") {
                    expanded = false
                    if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                        launchCamera()
                    } else {
                        cameraPermission.launch(Manifest.permission.CAMERA)
                    }
                }
            }
            MenuChoice("Photos") {
                expanded = false
                photos.launch(PickVisualMediaRequest(PickVisualMedia.ImageAndVideo))
            }
            MenuChoice("Files") {
                expanded = false
                files.launch(arrayOf("*/*"))
            }
            val clipboard = gateway.context.getSystemService(ClipboardManager::class.java)
            if (clipboard?.primaryClipDescription?.hasMimeType("image/*") == true) {
                MenuChoice("Paste picture") {
                    expanded = false
                    clipboard.primaryClip?.let { clip ->
                        val pictures = List(clip.itemCount) { clip.getItemAt(it).uri }.filterNotNull()
                        gateway.attach(draft, pictures, true)
                    }
                }
            }
        }
    }
}

@Composable
fun AttachedRow(gateway: Gateway, draft: String) {
    val files = gateway.attached[draft].orEmpty()
    val pending = gateway.pendingAttachments[draft].orEmpty()
    if (files.isEmpty() && pending.isEmpty()) return
    val look = LocalLook.current
    val cardShape = RoundedCornerShape(Rounded.card)
    val thumbShape = RoundedCornerShape(Rounded.card - 5.dp)
    Row(
        Modifier.horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        files.forEach { file ->
            key(file.str("id")) {
                val name = file.str("name")
                val path = file.str("path")
                val media = isMediaFile(name)
                val decoded by produceState<Pair<Boolean, Bitmap?>>(false to null, path, media) {
                    value = if (media && path.isNotEmpty()) {
                        true to withContext(Dispatchers.IO) { decodeThumbnail(path) }
                    } else {
                        true to null
                    }
                }
                val (hasLooked, preview) = decoded
                if (media && (preview != null || !hasLooked)) {
                    Row(
                        Modifier.background(look.raise2, cardShape).padding(start = 5.dp),
                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        if (preview != null) {
                            Image(
                                preview.asImageBitmap(), null,
                                Modifier.size(34.dp).clip(thumbShape),
                                contentScale = ContentScale.Crop
                            )
                        } else {
                            Box(Modifier.size(34.dp).clip(thumbShape).background(look.raise))
                        }
                        IconButton("x", "Remove $name") {
                            gateway.detach(draft, file)
                        }
                    }
                } else {
                    Row(
                        Modifier.background(look.raise2, cardShape).padding(start = 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Icon("file")
                        Text(
                            name, Modifier.widthIn(max = 180.dp), style = Type.control, color = look.text,
                            maxLines = 1, overflow = TextOverflow.MiddleEllipsis
                        )
                        IconButton("x", "Remove $name") {
                            gateway.detach(draft, file)
                        }
                    }
                }
            }
        }
        pending.forEach { item ->
            key("pending-${item.id}") {
                if (item.isMedia) {
                    Row(
                        Modifier.background(look.raise2, cardShape).padding(start = 5.dp),
                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Box(
                            Modifier.size(34.dp).clip(thumbShape).background(look.raise),
                            contentAlignment = Alignment.Center
                        ) {
                            val progress = item.progress
                            if (progress != null) {
                                Ring(progress, look.quiet, Modifier.size(16.dp), track = look.line)
                            } else {
                                Spinner(15.dp)
                            }
                        }
                        IconButton("x", "Cancel ${item.name}") {
                            gateway.cancelPending(draft, item.id)
                        }
                    }
                } else {
                    Row(
                        Modifier.background(look.raise2, cardShape).padding(start = 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Spinner(15.dp)
                        Text(
                            item.name, Modifier.widthIn(max = 180.dp), style = Type.control, color = look.quiet,
                            maxLines = 1, overflow = TextOverflow.MiddleEllipsis
                        )
                        IconButton("x", "Cancel ${item.name}") {
                            gateway.cancelPending(draft, item.id)
                        }
                    }
                }
            }
        }
    }
}
