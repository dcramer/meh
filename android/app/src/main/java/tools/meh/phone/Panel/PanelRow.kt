package tools.meh.phone

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size as ComposeSize
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun PanelRow(on: OnPanel, row: JSONObject) {
    val opens = on.follows(row)
    if (opens != null && !row.bool("is_a_pick")) {
        val kind = if (row.str("thread").isEmpty()) "step" else "thread"
        LaunchedEffect(Unit) { if (on.gateway.taps(kind) || on.gateway.taps(row.str("title"))) opens() }
    }
    val buttons = row.rows("buttons")
    val press = if (opens == null) Modifier else Modifier.press(!on.waits, opens)
    val indent = 14.dp * row.optInt("indent").coerceAtLeast(0)
    val timing = row.obj("timing")
    Column(Modifier.fillMaxWidth().background(LocalLook.current.panel)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(
                Modifier.weight(1f).then(press).heightIn(min = if (timing == null) 60.dp else 48.dp)
                    .padding(
                        start = 16.dp + indent,
                        top = 10.dp,
                        end = if (buttons.isEmpty()) 16.dp else 12.dp,
                        bottom = if (timing == null) 10.dp else 6.dp
                    ),
                verticalArrangement = Arrangement.Center
            ) {
                val hasTrend = row.rows("trend").isNotEmpty()
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    if (!row.isNull("state")) StateMark(row.str("state"), row.bool("working")) else RowIcon(row)
                    Words(row, Modifier.weight(1f))
                    row.counts()?.let { LineCounts(it) }
                    if (hasTrend && opens != null) SmallTrend(row)
                    val says = row.str("says")
                    if (says.isNotEmpty()) Text(says, style = Type.figures, color = LocalLook.current.text, maxLines = 1)
                    if (opens != null) Icon("chevron-right", 14.dp)
                }
                if (hasTrend && opens == null) BigTrend(row)
            }
            if (buttons.isNotEmpty()) FlowRow(
                Modifier.leavesWordsRoom().padding(end = 16.dp, top = 8.dp, bottom = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End), verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                for (button in buttons) PanelButton(on, button)
            }
        }
        if (timing != null) {
            Box(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 10.dp)) {
                WaterfallBar(timing, row.str("tone"))
            }
        }
    }
}

private fun Modifier.leavesWordsRoom() = layout { its, within ->
    val most = within.maxWidth * 55 / 100 + 16.dp.roundToPx()
    val drawn = its.measure(within.copy(minWidth = 0, maxWidth = most))
    layout(drawn.width, drawn.height) { drawn.place(0, 0) }
}

@Composable
private fun Words(row: JSONObject, modifier: Modifier) {
    val look = LocalLook.current
    val isPath = row.bool("mono")
    val tone = row.str("tone")
    Column(modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (tone == "good" || tone == "warn" || tone == "bad") {
                Box(Modifier.size(6.dp).background(panelToneColor(tone, look), CircleShape))
            }
            Text(
                row.str("title"), style = if (isPath) Type.code else Type.sans(Size.control, FontWeight.SemiBold),
                color = look.text, maxLines = 1,
                overflow = if (isPath) TextOverflow.MiddleEllipsis else TextOverflow.Ellipsis
            )
        }
        val detail = row.str("detail")
        if (detail.isNotEmpty()) {
            Text(detail, color = look.quiet, style = Type.note, maxLines = 3, overflow = TextOverflow.Ellipsis)
        }
        val body = row.str("body")
        if (body.isNotEmpty()) Text(body, color = look.quiet, style = Type.control)
    }
}

@Composable
private fun RowIcon(row: JSONObject) {
    val icon = row.str("icon")
    if (icon.isEmpty()) return
    val project = row.obj("project_icon")
    if (project != null) return ProjectIconView(project, 18.dp)
    val look = LocalLook.current
    val asset = when (icon) {
        "folder", "project" -> "folder"
        "passed" -> "circle-check"
        "failed" -> "circle-alert"
        "running" -> "ring"
        "skipped" -> "circle-dot"
        "person" -> "meh-face"
        else -> "file"
    }
    val color = when (icon) {
        "passed" -> look.open
        "failed" -> look.failed
        else -> look.quiet
    }
    val says = when (icon) {
        "passed" -> "Passed"
        "failed" -> "Failed"
        "running" -> "Running"
        "skipped" -> "Skipped"
        else -> null
    }
    val said = if (says == null) Modifier else Modifier.semantics { contentDescription = says }
    Box(said.width(18.dp), contentAlignment = Alignment.Center) { Icon(asset, 15.dp, color) }
}

@Composable
private fun WaterfallBar(timing: JSONObject, tone: String) {
    val look = LocalLook.current
    val left = timing.optDouble("left", 0.0).let { if (it.isFinite()) it.toFloat() else 0f }.coerceIn(0f, 1f)
    val width = timing.optDouble("width", 0.0).let { if (it.isFinite()) it.toFloat() else 0f }.coerceIn(0f, 1f - left)
    val barColor = if (tone == "good" || tone == "warn" || tone == "bad") panelToneColor(tone, look) else look.ring
    Canvas(Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(3.dp))) {
        val minW = 2.dp.toPx()
        val barW = (size.width * width).coerceAtLeast(minW).coerceAtMost(size.width)
        val barX = (size.width * left).coerceAtMost((size.width - barW).coerceAtLeast(0f))
        val barEnd = barX + barW
        if (barX > 0f) {
            drawRect(look.raise2, Offset.Zero, ComposeSize(barX, size.height))
        }
        if (barEnd < size.width) {
            drawRect(look.raise2, Offset(barEnd, 0f), ComposeSize(size.width - barEnd, size.height))
        }
        val midX = size.width * 0.5f
        drawLine(look.line.copy(alpha = 0.45f), Offset(midX, 0f), Offset(midX, size.height), strokeWidth = 1.dp.toPx())
        hatchBar(Rect(barX, 0f, barEnd, size.height), barColor)
    }
}
