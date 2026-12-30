package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.unit.dp
import kotlin.math.floor

private fun DrawScope.hatch(rect: Rect, brush: Brush) {
    val pitch = 4.dp.toPx()
    var x = floor((rect.left - 1.dp.toPx() - rect.bottom * 0.5f) / pitch) * pitch
    val lines = Path()
    while (x <= rect.right - rect.top * 0.5f + 1.dp.toPx()) {
        lines.moveTo(x + rect.top * 0.5f, rect.top)
        lines.lineTo(x + rect.bottom * 0.5f, rect.bottom)
        x += pitch
    }
    drawPath(lines, brush, style = Stroke(1.15.dp.toPx()))
}

internal fun DrawScope.hatchBar(rect: Rect, color: Color, vertical: Boolean = false) {
    val cap = 2.dp.toPx()
    val body = if (vertical) rect.copy(top = minOf(rect.top + cap, rect.bottom))
        else rect.copy(right = maxOf(rect.right - cap, rect.left))
    val end = if (vertical) rect.copy(bottom = body.top) else rect.copy(left = body.right)
    drawRect(color, end.topLeft, end.size)
    clipRect(body.left, body.top, body.right, body.bottom) {
        hatch(body, SolidColor(color))
    }
}

internal fun Modifier.hatchBar(color: Color, shape: Shape, vertical: Boolean = false) =
    clip(shape).drawBehind { hatchBar(Rect(Offset.Zero, size), color, vertical) }

@Composable
internal fun HatchMeter(share: Float, color: Color, track: Color, modifier: Modifier) {
    Spacer(modifier.fillMaxWidth().clip(CircleShape).drawBehind {
        val width = if (share > 0f) (size.width * share).coerceAtLeast(2.dp.toPx()).coerceAtMost(size.width) else 0f
        val rest = Rect(width, 0f, size.width, size.height)
        drawRect(track, rest.topLeft, rest.size)
        if (width > 0f) hatchBar(Rect(0f, 0f, width, size.height), color)
    })
}

internal fun DrawScope.hatchBelow(
    a: Offset,
    b: Offset,
    bottom: Float,
    color: Color,
    fadePx: Float = 76.dp.toPx()
) {
    if (b.x <= a.x || fadePx <= 0f) return
    val area = Path().apply {
        moveTo(a.x, a.y)
        lineTo(b.x, b.y)
        lineTo(b.x, bottom)
        lineTo(a.x, bottom)
        close()
    }
    val slope = (b.y - a.y) / (b.x - a.x)
    val dy = fadePx / (1f + slope * slope)
    val end = a + Offset(-slope * dy, dy)
    val gradient = Brush.linearGradient(listOf(color.copy(alpha = color.alpha * 0.65f), color.copy(alpha = 0f)), a, end)
    clipPath(area) { hatch(area.getBounds(), gradient) }
}
