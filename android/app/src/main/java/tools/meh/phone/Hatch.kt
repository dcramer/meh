package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.unit.dp
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.sin

internal val chartLine = 1.2.dp

private fun chance(i: Int, j: Int): Float {
    val n = sin(i * 12.9898 + j * 78.233) * 43_758.547
    return (n - floor(n)).toFloat()
}

private const val TONES = 6

private class Hatching {
    private val tones = List(TONES) { Path() }
    private val ends = arrayOfNulls<Offset>(TONES)

    fun push(from: Offset, to: Offset, ink: Float) {
        val tone = ceil(ink * TONES).toInt().coerceIn(1, TONES) - 1
        if (ends[tone] != from) tones[tone].moveTo(from.x, from.y)
        tones[tone].lineTo(to.x, to.y)
        ends[tone] = to
    }

    fun draw(scope: DrawScope, color: Color) = with(scope) {
        tones.forEachIndexed { tone, lines ->
            if (ends[tone] != null) {
                drawPath(lines, color.copy(alpha = color.alpha * (tone + 1) / TONES), style = Stroke(0.7.dp.toPx()))
            }
        }
    }
}

internal fun DrawScope.hatchBar(rect: Rect, color: Color, vertical: Boolean = false) {
    if (rect.width <= 0f || rect.height <= 0f) return
    val pitch = 2.dp.toPx()
    val hatching = Hatching()
    val first = ceil((rect.left - rect.bottom * 0.5f) / pitch).toInt()
    val last = floor((rect.right - rect.top * 0.5f) / pitch).toInt()
    for (index in first..last) {
        val offset = index * pitch
        val from = maxOf((rect.left - offset) * 2, rect.top)
        var to = minOf((rect.right - offset) * 2, rect.bottom)
        if (!vertical && rect.height >= 12.dp.toPx() && index.mod(2) == 0) {
            to = minOf(to, rect.top + rect.height * (0.45f + 0.4f * chance(index, 2)))
        }
        if (to <= from) continue
        val ink = if (vertical) (if (index.mod(3) == 0) 0.6f else 1f) * (1 - 0.62f * (from - rect.top) / rect.height)
            else 0.75f
        hatching.push(Offset(offset + from * 0.5f, from), Offset(offset + to * 0.5f, to), ink)
    }
    clipRect(rect.left, rect.top, rect.right, rect.bottom) {
        hatching.draw(this, color)
        val edge = 1.dp.toPx()
        drawRect(color, rect.topLeft, Size(rect.width, edge))
        drawRect(color, Offset(rect.right - edge, rect.top), Size(edge, rect.height), alpha = if (vertical) 0.9f else 1f)
    }
}

internal fun Modifier.hatchBar(color: Color, shape: Shape, vertical: Boolean = false) =
    clip(shape).drawBehind { hatchBar(Rect(Offset.Zero, size), color, vertical) }

@Composable
internal fun HatchMeter(share: Float, color: Color, modifier: Modifier) {
    Spacer(modifier.fillMaxWidth().drawBehind {
        val width = if (share > 0f) (size.width * share).coerceAtLeast(2.dp.toPx()).coerceAtMost(size.width) else 0f
        val edge = 1.dp.toPx()
        drawRect(color, Offset(0f, size.height - edge), Size(size.width, edge), alpha = 0.5f)
        hatchBar(Rect(0f, 0f, width, size.height), color)
    })
}

internal fun DrawScope.hatchBelow(points: List<Offset?>, bottom: Float, color: Color) {
    val segments = points.zipWithNext().mapNotNull { (a, b) -> if (a != null && b != null && b.x > a.x) a to b else null }
    if (segments.isEmpty()) return
    val pitch = 2.dp.toPx()
    val top = minOf(bottom, segments.minOf { (a, b) -> minOf(a.y, b.y) })
    val first = ceil((segments.first().first.x - bottom * 0.5f) / pitch).toInt()
    val last = floor((segments.last().second.x - top * 0.5f) / pitch).toInt()
    val rows = ceil((bottom - top) / pitch).toInt()
    val hatching = Hatching()
    for (index in first..last) {
        val roll = chance(index, 1)
        var shaded: Boolean? = null
        var previous: Offset? = null
        var at = 0
        for (row in 0..rows) {
            val y = minOf(top + row * pitch, bottom)
            val x = index * pitch + y * 0.5f
            while (at < segments.size && segments[at].second.x < x) at++
            val (a, b) = segments[minOf(at, segments.lastIndex)]
            val ridge = a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x)
            if (x < a.x || x > b.x || ridge > y) {
                shaded = null
                previous = null
                continue
            }
            val slope = (b.y - a.y) / (b.x - a.x)
            val isSteeperThanHatch = slope >= 2
            val isShaded = isSteeperThanHatch || (shaded ?: (slope > 0))
            shaded = isShaded
            val depth = (y - ridge) / maxOf(bottom - ridge, 0.001f)
            val reach = if (isShaded) 0.62f + 0.3f * roll else 0.16f + 0.16f * roll
            if (depth > reach || !isShaded && index.mod(3) != 0) {
                previous = null
                continue
            }
            val point = Offset(x, y)
            previous?.let { hatching.push(it, point, (if (isShaded) 0.85f else 0.6f) * (1 - 0.7f * depth)) }
            previous = point
        }
    }
    hatching.draw(this, color)
}
