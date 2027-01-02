package tools.meh.phone

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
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

internal fun Context.openLink(url: String) {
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
    File(asked.getString("picture")).copyTo(file, overwrite = true)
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
    var exportingEpoch by rememberSaveable { mutableIntStateOf(0) }
    val save = rememberLauncherForActivityResult(StartActivityForResult()) { result ->
        val file = exporting ?: return@rememberLauncherForActivityResult
        val epoch = exportingEpoch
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
                if (gateway.gatewayEpoch == epoch) gateway.toast("failed", "Couldn't save the file.")
            } finally {
                file.parentFile?.deleteRecursively()
            }
        }
    }
    LaunchedEffect(exporting, gateway.saves.size) {
        if (exporting != null) return@LaunchedEffect
        val file = gateway.saves.removeFirstOrNull() ?: return@LaunchedEffect
        val epoch = gateway.gatewayEpoch
        try {
            save.launch(createDocument(file.name))
            exporting = file
            exportingEpoch = epoch
        } catch (_: ActivityNotFoundException) {
            file.parentFile?.deleteRecursively()
            if (gateway.gatewayEpoch == epoch) gateway.toast("failed", "Couldn't save the file.")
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
                    }
                } catch (error: CancellationException) {
                    throw error
                } catch (_: Exception) {
                    val words = when (action) {
                        "open_link" -> "Couldn't open that link."
                        else -> "Couldn't copy to clipboard."
                    }
                    gateway.toast("failed", words)
                }
            }
        }
        onDispose { gateway.pageAsked = null }
    }
}
