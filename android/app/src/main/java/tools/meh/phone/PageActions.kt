package tools.meh.phone

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Base64
import android.webkit.MimeTypeMap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.FileProvider
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

private fun Context.openLink(url: String) {
    val uri = Uri.parse(url)
    val intent = when (uri.scheme) {
        "https", "http" -> {
            if (uri.host.isNullOrBlank()) return
            Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE)
        }
        "mailto" -> Intent(Intent.ACTION_SENDTO, uri)
        else -> return
    }
    startActivity(intent)
}

private suspend fun Context.copyPicture(asked: JSONObject): ClipData = withContext(Dispatchers.IO) {
    val mime = asked.str("mime").substringBefore(';')
    require(mime.startsWith("image/"))
    val extension = checkNotNull(MimeTypeMap.getSingleton().getExtensionFromMimeType(mime))
    val copies = File(cacheDir, "copies")
    copies.mkdirs()
    val previous = copies.listFiles().orEmpty()
    val file = File.createTempFile("picture-", ".$extension", copies)
    file.writeBytes(Base64.decode(asked.getString("bytes"), Base64.DEFAULT))
    previous.forEach { it.delete() }
    val uri = FileProvider.getUriForFile(this@copyPicture, "$packageName.copies", file)
    ClipData.newUri(contentResolver, "meh", uri)
}

private fun createDocument(name: String): Intent {
    val extension = name.substringAfterLast('.', "").lowercase()
    return Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
        addCategory(Intent.CATEGORY_OPENABLE)
        type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: "application/octet-stream"
        putExtra(Intent.EXTRA_TITLE, name)
    }
}

@Composable
fun PageActions(gateway: Gateway) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var exporting by rememberSaveable { mutableStateOf<File?>(null) }
    var preparing by remember { mutableStateOf(false) }
    val save = rememberLauncherForActivityResult(StartActivityForResult()) { result ->
        val file = exporting ?: return@rememberLauncherForActivityResult
        exporting = null
        gateway.scope.launch {
            try {
                val uri = result.data?.data
                if (result.resultCode == Activity.RESULT_OK && uri != null) {
                    require(uri.scheme == ContentResolver.SCHEME_CONTENT)
                    withContext(Dispatchers.IO) {
                        checkNotNull(context.contentResolver.openOutputStream(uri)).use { output ->
                            file.inputStream().use { it.copyTo(output) }
                        }
                    }
                }
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                gateway.trouble = "Couldn't save the file."
            } finally {
                file.delete()
            }
        }
    }

    DisposableEffect(gateway, context) {
        gateway.pageAsked = { asked ->
            scope.launch {
                val action = asked.str("heard")
                try {
                    when (action) {
                        "open_link" -> context.openLink(asked.str("url"))
                        "copy" -> {
                            val clipboard = checkNotNull(context.getSystemService(ClipboardManager::class.java))
                            val clip = if (asked.has("text")) {
                                ClipData.newPlainText("meh", asked.str("text"))
                            } else {
                                context.copyPicture(asked)
                            }
                            clipboard.setPrimaryClip(clip)
                        }
                        "save" -> {
                            if (preparing || exporting != null) return@launch
                            preparing = true
                            try {
                                exporting = withContext(Dispatchers.IO) {
                                    val bytes = Base64.decode(asked.getString("bytes"), Base64.DEFAULT)
                                    File.createTempFile("export-", null, context.cacheDir).apply { writeBytes(bytes) }
                                }
                                save.launch(createDocument(asked.str("name").ifBlank { "attachment" }))
                            } finally {
                                preparing = false
                            }
                        }
                    }
                } catch (error: CancellationException) {
                    throw error
                } catch (_: Exception) {
                    gateway.trouble = when (action) {
                        "open_link" -> "Couldn't open that link."
                        "copy" -> "Couldn't copy that."
                        else -> {
                            exporting?.delete()
                            exporting = null
                            "Couldn't save the file."
                        }
                    }
                }
            }
        }
        onDispose { gateway.pageAsked = null }
    }
}
