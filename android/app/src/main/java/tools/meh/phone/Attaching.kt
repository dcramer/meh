package tools.meh.phone

import android.content.ClipboardManager
import android.content.ContentResolver
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val mostBytes = 20 * 1024 * 1024
private const val mostFailuresTold = 3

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
    val file = File.createTempFile("attached-", null, cache)
    try {
        file.outputStream().use { output ->
            if (jpeg) {
                val photo = small(ImageDecoder.createSource(this, uri), 2048)
                check(photo.compress(Bitmap.CompressFormat.JPEG, 85, output))
            } else {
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
        }
    } catch (error: Exception) {
        file.delete()
        throw error
    }
    return Brought(title, file)
}

private fun Gateway.attach(draft: String, uris: List<Uri>, pictures: Boolean) {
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
                failures += error.message?.takeIf { it.startsWith("Couldn't") } ?: "Couldn't read that file."
                trouble = failures.toList().takeLast(mostFailuresTold).joinToString("\n")
            }
        }
    }
}

@Composable
fun AttachButton(gateway: Gateway, draft: String) {
    var expanded by remember { mutableStateOf(false) }
    val photos = rememberLauncherForActivityResult(PickMultipleVisualMedia()) { gateway.attach(draft, it, true) }
    val files = rememberLauncherForActivityResult(OpenMultipleDocuments()) { gateway.attach(draft, it, false) }
    Box {
        IconButton("paperclip", "Attach files") { expanded = true }
        Menu(expanded, { expanded = false }, 180.dp) {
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
