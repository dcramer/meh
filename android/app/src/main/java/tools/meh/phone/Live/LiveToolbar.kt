package tools.meh.phone

import android.graphics.Bitmap
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size as Area
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp

internal val MAP_WIDE = 76.dp
internal val MAP_HIGH = 44.dp

@Composable
internal fun Dock(picture: LivePicture, capture: () -> Unit) {
    val glass = picture.glass
    val keys = picture.keys
    Row(
        Modifier.fillMaxWidth().height(60.dp).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (glass.modes.isNotEmpty()) IconSegments(glass.modes.map { Triple(it, it.icon, it.label) }, glass.mode) { mode ->
            if (mode != Mode.Interact) keys.show(false)
            picture.does("switches", "to" to mode.id)
        }
        BoxWithConstraints(Modifier.weight(1f), contentAlignment = Alignment.Center) {
            val small = picture.small
            if (small != null && !glass.looks) Map(small, picture, minOf(MAP_WIDE, maxWidth - 12.dp))
        }
        if (glass.mode == Mode.Interact) {
            IconButton("keyboard", if (keys.typing) "Hide the keyboard" else "Type", keys.typing) { keys.show(!keys.typing) }
        } else if (glass.canFollow) {
            IconButton("locate-fixed", "Follow the agent", glass.follows) { picture.does("follows") }
        }
        IconButton("scan", "Fit to screen", glass.seesAll) { picture.does("sees_all") }
        IconButton("camera", "Add an image to your message") { if (picture.hasPicture) capture() }
    }
}

@Composable
private fun Map(small: Bitmap, picture: LivePicture, most: Dp) {
    val tones = LocalLook.current.tones
    val by = minOf(most.value / small.width, MAP_HIGH.value / small.height)
    val image = small.asImageBitmap()
    Spacer(
        Modifier.size((small.width * by).dp, (small.height * by).dp).clip(RoundedCornerShape(4.dp))
            .semantics { contentDescription = "Map" }
            .pointerInput(picture) {
                fun points(phase: String, at: Offset) =
                    picture.does("points_on_the_map", "is" to phase, "x" to at.x / size.width, "y" to at.y / size.height)
                awaitEachGesture {
                    val down = awaitFirstDown()
                    points("begins", down.position)
                    drag(down.id) {
                        it.consume()
                        points("moves", it.position)
                    }
                }
            }
            .drawBehind {
                drawImage(image, dstSize = IntSize(size.width.toInt(), size.height.toInt()))
                val sees = picture.glass.sees ?: return@drawBehind
                val part = Rect(Offset(sees.left * size.width, sees.top * size.height),
                    Area(sees.width * size.width, sees.height * size.height))
                val round = CornerRadius(3.dp.toPx())
                clipPath(Path().apply { addRoundRect(RoundRect(part, round)) }, ClipOp.Difference) {
                    drawRect(tones.dark, alpha = 0.62f)
                }
                val line = 1.5.dp.toPx()
                drawRoundRect(tones.light, part.topLeft + Offset(line / 2, line / 2),
                    Area(part.width - line, part.height - line), round, Stroke(line))
            }
    )
}
