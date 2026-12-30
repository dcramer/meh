package tools.meh.phone

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size as Extent
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import org.json.JSONObject

private const val OPEN = 0.28f
private const val DASHES = 8

@Composable
internal fun BellUpdate(mark: String) {
    val color = LocalLook.current.text
    val angle = spinAngle(mark == "turning", 1600L)
    Canvas(Modifier.size(8.dp)) {
        val line = Stroke(2.dp.toPx())
        drawCircle(color.copy(alpha = 0.3f), style = line)
        if (mark == "turning") drawArc(color, angle() - 90, 90f, false, style = line)
    }
}

@Composable
private fun UpdateRing(stage: String, share: Float?) {
    val look = LocalLook.current
    val waits = stage == "waiting"
    val color = if (waits) look.faint else look.quiet
    val angle = spinAngle(!waits && share == null, 1600L)
    Canvas(Modifier.size(Size.icon)) {
        val unit = size.width / 24
        val wide = 1.4.dp.toPx()
        val radius = (size.width - 2 * wide) / 2
        val at = { x: Float, y: Float -> Offset(x * unit, y * unit) }
        for ((from, to) in listOf(at(8f, 12f) to at(12f, 8f), at(12f, 8f) to at(16f, 12f), at(12f, 16f) to at(12f, 8f))) {
            drawLine(color, from, to, wide, StrokeCap.Round)
        }
        if (waits) {
            val dash = (2 * PI * radius / DASHES).toFloat()
            val dashes = PathEffect.dashPathEffect(floatArrayOf(dash * 0.6f, dash * 0.4f))
            drawCircle(color, radius, style = Stroke(wide, pathEffect = dashes))
        } else {
            drawCircle(look.raise3, radius, style = Stroke(wide))
            val corner = Offset(center.x - radius, center.y - radius)
            drawArc(
                color, angle() - 90, 360 * (share ?: OPEN), false, corner, Extent(2 * radius, 2 * radius),
                style = Stroke(wide)
            )
        }
    }
}

@Composable
internal fun UpdateRow(update: JSONObject) {
    val look = LocalLook.current
    val stage = update.str("stage")
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row)
            .clearAndSetSemantics { contentDescription = update.str("aloud") },
        horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(update.str("logo"), color = look.quiet)
        SharesItsRoom(Modifier.weight(1f), atTheEnd = true) {
            NameAndVersion(update, "name", look.text)
            Text(update.str("status"), style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (stage == "done") Icon("circle-check", color = look.quiet)
        else UpdateRing(stage, if (update.isNull("share")) null else update.getDouble("share").toFloat())
    }
}

@Composable
internal fun NameAndVersion(its: JSONObject, name: String, color: Color) {
    Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
        Text(
            its.str(name), Modifier.weight(1f, fill = false).alignByBaseline(), style = Type.control, color = color,
            maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        if (!its.isNull("version")) Text(
            its.str("version"), Modifier.alignByBaseline(), style = Type.note, color = LocalLook.current.quiet, maxLines = 1
        )
    }
}
