package tools.meh.phone

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import com.caverock.androidsvg.SVG
import java.nio.ByteBuffer
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

private fun decode(panel: JSONObject): ImageBitmap {
    val bytes = Base64.decode(panel.getString("image"), Base64.DEFAULT)
    if (panel.str("mime").substringBefore(';') == "image/svg+xml") {
        SVG.setInternalEntitiesEnabled(false)
        val svg = SVG.getFromInputStream(bytes.inputStream())
        val ratio = svg.documentAspectRatio.takeIf { it.isFinite() && it > 0f } ?: 1f
        val width = minOf(2048f, 2048f * ratio).roundToInt().coerceAtLeast(1)
        val height = minOf(2048f, 2048f / ratio).roundToInt().coerceAtLeast(1)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        if (svg.documentViewBox == null && svg.documentWidth > 0 && svg.documentHeight > 0) {
            svg.setDocumentViewBox(0f, 0f, svg.documentWidth, svg.documentHeight)
        }
        svg.setDocumentWidth("100%")
        svg.setDocumentHeight("100%")
        svg.renderToCanvas(Canvas(bitmap))
        return bitmap.asImageBitmap()
    }
    val source = ImageDecoder.createSource(ByteBuffer.wrap(bytes))
    return ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
        val longest = maxOf(info.size.width, info.size.height)
        if (longest > 4096) decoder.setTargetSampleSize(1 + (longest - 1) / 4096)
    }.asImageBitmap()
}

@Composable
fun PanelPicture(on: OnPanel, node: JSONObject) {
    val path = node.str("path")
    var picture by remember(on.thread, path) { mutableStateOf<JSONObject?>(null) }
    var trouble by remember(on.thread, path) { mutableStateOf("") }
    LaunchedEffect(node.str("mark"), path) {
        trouble = ""
        try {
            picture = on.gateway.request(json("ask" to "picture", "thread" to on.thread, "path" to path)) as JSONObject
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            picture = null
            trouble = error.message ?: "Couldn't open that."
            on.gateway.panelReady = true
        }
    }
    val shown = picture
    when {
        shown != null -> PanelImage(on.gateway, shown, node.str("name"))
        trouble.isNotEmpty() -> PanelFailure(trouble, on.again)
        else -> PanelLoading()
    }
}

@Composable
fun PanelImage(gateway: Gateway, panel: JSONObject, title: String) {
    var image by remember { mutableStateOf<ImageBitmap?>(null) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(panel) {
        failed = false
        try {
            image = withContext(Dispatchers.Default) { decode(panel) }
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            image = null
            failed = true
        }
        gateway.panelReady = true
    }
    val loaded = image
    when {
        loaded != null -> ZoomableImage(loaded, title)
        failed -> Box(Modifier.padding(16.dp)) { FailedLine("Couldn't read that picture.") }
        else -> PanelLoading()
    }
}

@Composable
private fun ZoomableImage(image: ImageBitmap, title: String) {
    var scale by remember(image) { mutableFloatStateOf(1f) }
    var pan by remember(image) { mutableStateOf(Offset.Zero) }
    Box(Modifier.fillMaxSize().clipToBounds().pointerInput(image) {
        detectTransformGestures { center, drag, zoom, _ ->
            val next = (scale * zoom).coerceIn(1f, 5f)
            val anchor = center - Offset(size.width / 2f, size.height / 2f)
            val delta = anchor + (pan - anchor) * (next / scale) + drag
            val fit = minOf(size.width.toFloat() / image.width, size.height.toFloat() / image.height)
            val x = maxOf(0f, image.width * fit * next - size.width) / 2
            val y = maxOf(0f, image.height * fit * next - size.height) / 2
            pan = Offset(delta.x.coerceIn(-x, x), delta.y.coerceIn(-y, y))
            scale = next
        }
    }) {
        Image(
            image, title,
            Modifier.fillMaxSize().graphicsLayer {
                scaleX = scale
                scaleY = scale
                translationX = pan.x
                translationY = pan.y
            }
        )
    }
}
