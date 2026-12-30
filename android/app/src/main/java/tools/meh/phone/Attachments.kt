package tools.meh.phone

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.ImageDecoder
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
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val mostBytes = 20 * 1024 * 1024
private const val mostFailuresTold = 3
private const val cameraDenied = "meh can't use the camera. Allow it in Settings."
private val activeCameraFiles = ConcurrentHashMap.newKeySet<String>()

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

private data class Brought(val name: String, val file: File)

private fun ContentResolver.attachment(uri: Uri, media: Boolean, cache: File): Brought {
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
    if (jpeg) return Brought(title, small(ImageDecoder.createSource(this, uri), 2048).asJpeg(cache))
    val file = File.createTempFile("attached-", null, cache)
    try {
        file.outputStream().use { output ->
            checkNotNull(openInputStream(uri)).use { input ->
                var size = 0
                val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
                while (true) {
                    val read = input.read(buffer)
                    if (read < 0) break
                    size += read
                    if (size > mostBytes) error("Couldn't attach $title. The limit is 20 MB.")
                    output.write(buffer, 0, read)
                }
            }
        }
    } catch (error: Exception) {
        file.delete()
        throw error
    }
    return Brought(title, file)
}

private fun Gateway.attach(draft: String, uris: List<Uri>, pictures: Boolean) {
    val epoch = gatewayEpoch
    scope.launch {
        val failures = linkedSetOf<String>()
        arrives(draft) { set ->
            for (uri in uris) try {
                val brought = withContext(Dispatchers.IO) {
                    context.contentResolver.attachment(uri, pictures, context.cacheDir)
                }
                attach(draft, brought.name, brought.file, set)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                val message = error.message?.takeIf { it.startsWith("Couldn't") } ?: "Couldn't read that file."
                if (failures.add(message) && failures.size <= mostFailuresTold && gatewayEpoch == epoch) {
                    toast("failed", message)
                }
            }
        }
    }
}

private fun Gateway.attachPhoto(draft: String, captured: File) {
    val epoch = gatewayEpoch
    activeCameraFiles.add(captured.path)
    scope.launch {
        try {
            arrives(draft) { set ->
                val jpeg = try {
                    withContext(Dispatchers.IO) {
                        try {
                            small(ImageDecoder.createSource(captured), 2048).asJpeg(context.cacheDir)
                        } finally {
                            captured.delete()
                            activeCameraFiles.remove(captured.path)
                        }
                    }
                } catch (error: CancellationException) {
                    throw error
                } catch (_: Exception) {
                    if (gatewayEpoch == epoch) toast("failed", "Couldn't read that photo.")
                    return@arrives
                }
                try {
                    attach(draft, "photo.jpg", jpeg, set)
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    val message = error.message?.takeIf { it.isNotBlank() } ?: "Couldn't attach that photo."
                    if (gatewayEpoch == epoch) toast("failed", message)
                }
            }
        } catch (error: CancellationException) {
            withContext(NonCancellable + Dispatchers.IO) {
                captured.delete()
                activeCameraFiles.remove(captured.path)
            }
            throw error
        } finally {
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
                MenuChoice("Take photo") {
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
    if (files.isEmpty()) return
    val look = LocalLook.current
    Row(
        Modifier.horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        files.forEach { file ->
            key(file.str("id")) {
                val name = file.str("name")
                val path = file.str("path")
                val picture by produceState<Bitmap?>(null, path) {
                    value = withContext(Dispatchers.IO) {
                        runCatching { small(ImageDecoder.createSource(File(path)), 120) }.getOrNull()
                    }
                }
                Row(
                    Modifier.background(look.raise2, RoundedCornerShape(Rounded.card)).padding(start = 5.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    val preview = picture
                    if (preview != null) {
                        Image(
                            preview.asImageBitmap(), null,
                            Modifier.size(34.dp).clip(RoundedCornerShape(Rounded.card - 5.dp)),
                            contentScale = ContentScale.Crop
                        )
                    } else {
                        Icon("file")
                    }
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
}
