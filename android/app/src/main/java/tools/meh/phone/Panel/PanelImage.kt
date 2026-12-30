package tools.meh.phone

import android.graphics.ImageDecoder
import androidx.compose.foundation.Image
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

private val ImageBitmap.ratio get() = (width.toFloat() / height).coerceIn(0.01f, 100f)

private fun decode(panel: JSONObject): ImageBitmap {
    val source = ImageDecoder.createSource(File(panel.getString("picture")))
    return ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
        val longest = maxOf(info.size.width, info.size.height)
        if (longest > 4096) decoder.setTargetSampleSize(1 + (longest - 1) / 4096)
    }.asImageBitmap()
}

@Composable
fun PanelPicture(on: OnPanel, node: JSONObject, modifier: Modifier) {
    val path = node.str("path")
    var picture by remember(on.thread, path) { mutableStateOf<JSONObject?>(null) }
    var trouble by remember(on.thread, path) { mutableStateOf("") }
    var ratio by rememberSaveable(on.thread, path) { mutableStateOf<Float?>(null) }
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
        shown != null -> PanelImage(on.gateway, shown, node.str("name"), modifier, ratio) { ratio = it }
        trouble.isNotEmpty() -> PanelFailure(trouble, on.again)
        else -> PictureLoading(modifier, ratio)
    }
}

@Composable
private fun PictureLoading(modifier: Modifier, ratio: Float?) {
    Box(modifier, Alignment.Center) {
        Spacer(ratio?.let { Modifier.aspectRatio(it) } ?: Modifier.height(Size.row))
        PanelLoading(Modifier)
    }
}

@Composable
private fun PanelImage(
    gateway: Gateway, panel: JSONObject, title: String, modifier: Modifier, ratio: Float?, measured: (Float) -> Unit
) {
    var image by remember { mutableStateOf<ImageBitmap?>(null) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(panel) {
        failed = false
        try {
            image = withContext(Dispatchers.Default) { decode(panel) }.also { measured(it.ratio) }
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
        loaded != null -> ZoomableImage(loaded, title, modifier)
        failed -> Box(Modifier.padding(16.dp)) { FailedLine("Couldn't read that picture.") }
        else -> PictureLoading(modifier, ratio)
    }
}

@Composable
private fun ZoomableImage(image: ImageBitmap, title: String, modifier: Modifier) {
    var scale by remember(image) { mutableFloatStateOf(1f) }
    var pan by remember(image) { mutableStateOf(Offset.Zero) }
    Box(modifier.clipToBounds().pointerInput(image) {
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
    }, Alignment.Center) {
        Image(
            image, title,
            Modifier.aspectRatio(image.ratio).graphicsLayer {
                scaleX = scale
                scaleY = scale
                translationX = pan.x
                translationY = pan.y
            }
        )
    }
}
