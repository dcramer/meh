package tools.meh.phone

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import org.json.JSONObject

private class Point(node: JSONObject) {
    val share = if (node.isNull("share")) null else node.optDouble("share").toFloat()
    val says = node.str("says")
}

private fun DrawScope.placed(points: List<Point>, index: Int): Offset? {
    val share = points[index].share ?: return null
    val between = size.width / points.size
    return Offset(between * (index + 0.5f), size.height - 4.dp.toPx() - share * (size.height - 9.dp.toPx()))
}

private fun DrawScope.trend(points: List<Point>, color: Color) {
    val line = Path()
    var isOn = false
    for (index in points.indices) {
        val at = placed(points, index)
        if (at != null) {
            if (isOn) line.lineTo(at.x, at.y) else {
                line.moveTo(at.x, at.y)
                line.lineTo(at.x, at.y)
            }
        }
        isOn = at != null
    }
    drawPath(line, color, style = Stroke(2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
}

@Composable
fun SmallTrend(row: JSONObject) {
    val quiet = LocalLook.current.quiet
    val points = remember(row) { row.rows("trend").map(::Point) }
    Canvas(Modifier.size(84.dp, 32.dp)) {
        trend(points, quiet)
        placed(points, row.getInt("last"))?.let { drawCircle(quiet, 3.5.dp.toPx(), it) }
    }
}

@Composable
fun BigTrend(row: JSONObject) {
    val look = LocalLook.current
    val points = remember(row) { row.rows("trend").map(::Point) }
    var read by rememberSaveable(row.str("title"), points.size) { mutableIntStateOf(row.getInt("last")) }
    val says = points[read].says
    fun reads(index: Int) {
        read = index.coerceIn(points.indices)
    }
    val finger = Modifier.pointerInput(points.size) {
        fun reads(x: Float) = reads((x / size.width * points.size).toInt())
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            val slid = awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() }
            if (slid == null) {
                val up = currentEvent.changes.find { it.id == down.id && it.changedToUp() } ?: return@awaitEachGesture
                val isTap = (up.position - down.position).getDistance() < viewConfiguration.touchSlop
                if (isTap) reads(up.position.x)
                return@awaitEachGesture
            }
            reads(slid.position.x)
            horizontalDrag(slid.id) {
                reads(it.position.x)
                it.consume()
            }
        }
    }
    val steps = Modifier.clearAndSetSemantics {
        contentDescription = row.str("title")
        stateDescription = says
        val last = points.lastIndex.toFloat()
        progressBarRangeInfo = ProgressBarRangeInfo(read.toFloat(), 0f..last, (points.size - 2).coerceAtLeast(0))
        setProgress { reads(it.roundToInt()); true }
    }
    Text(
        says, Modifier.padding(top = 12.dp).clearAndSetSemantics {}, style = Type.figures.copy(fontSize = Size.besideTitle), color = look.quiet,
        maxLines = 1, overflow = TextOverflow.Ellipsis
    )
    Canvas(Modifier.padding(top = 6.dp).fillMaxWidth().height(84.dp).then(steps).then(finger)) {
        trend(points, look.quiet)
        placed(points, read)?.let { drawCircle(look.text, 4.5.dp.toPx(), it) }
    }
}

@Composable
private fun Card(content: @Composable BoxWithConstraintsScope.() -> Unit) {
    BoxWithConstraints(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Rounded.popup)).background(LocalLook.current.panel)
            .padding(vertical = 14.dp),
        content = content
    )
}

@Composable
private fun Cell(
    words: String, style: TextStyle, height: Dp, modifier: Modifier = Modifier, says: String? = null,
    align: TextAlign = TextAlign.Start, color: Color = LocalLook.current.text
) {
    val said = if (says == null) Modifier.clearAndSetSemantics {} else Modifier.clearAndSetSemantics { contentDescription = says }
    Box(modifier.height(height).then(said), contentAlignment = Alignment.CenterStart) {
        Text(
            words, Modifier.fillMaxWidth(), style = style, color = color, textAlign = align,
            maxLines = 1, overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
fun PanelShares(node: JSONObject) {
    val look = LocalLook.current
    val shares = node.rows("shares")
    val high = 32.dp * LocalDensity.current.fontScale.coerceAtLeast(1f)
    Card {
        Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Column(Modifier.width(112.dp)) {
                for (its in shares) {
                    Cell(its.str("label"), Type.control, high, says = "${its.str("label")}, ${its.str("says")}")
                }
            }
            Column(Modifier.weight(1f)) {
                for (its in shares) Box(Modifier.height(high), contentAlignment = Alignment.CenterStart) {
                    val end = RoundedCornerShape(topEnd = 4.dp, bottomEnd = 4.dp)
                    val share = its.optDouble("share", 0.0).toFloat()
                    Spacer(Modifier.widthIn(min = 2.dp).fillMaxWidth(share).height(12.dp).background(look.bar, end))
                }
            }
            Column(Modifier.widthIn(min = 46.dp).width(IntrinsicSize.Max)) {
                for (its in shares) Cell(its.str("says"), Type.figures, high, align = TextAlign.End)
            }
        }
    }
}

private val inside = 16.dp
private val besideCell = 10.dp
private val besideWideCell = 24.dp

@Composable
fun PanelTable(node: JSONObject) {
    val look = LocalLook.current
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val head = remember(node) { node.strings("head") }
    val rows = remember(node) {
        val all = node.getJSONArray("rows")
        List(all.length()) { row -> all.getJSONArray(row).let { cells -> List(cells.length()) { cells.getString(it) } } }
    }
    val heads = Type.note
    val cells = Type.figures
    fun wide(words: String, style: TextStyle) = measurer.measure(words, style, softWrap = false).size.width
    val widths = remember(node, density) {
        head.mapIndexed { column, name ->
            val longest = name.split(' ').maxOf { wide(it, heads) }
            maxOf(longest, rows.maxOfOrNull { wide(it[column], cells) } ?: 0)
        }
    }
    val row = with(density) { measurer.measure("0", cells).size.height.toDp() } + 16.dp

    fun highest(widths: List<Int>) = with(density) {
        val all = head.zip(widths).map { (name, most) ->
            measurer.measure(name, heads, constraints = Constraints(maxWidth = most.coerceAtLeast(1))).size.height
        }
        (all.maxOrNull() ?: 0).toDp() + 6.dp
    }

    @Composable
    fun Column(column: Int, width: Dp, top: Dp, padding: PaddingValues) {
        val align = if (column == 0) TextAlign.Start else TextAlign.End
        Column(Modifier.padding(padding).width(width)) {
            Box(Modifier.fillMaxWidth().height(top).padding(bottom = 6.dp).clearAndSetSemantics {}, Alignment.BottomStart) {
                Text(head[column], Modifier.fillMaxWidth(), style = heads, color = look.quiet, textAlign = align)
            }
            for (its in rows) {
                val all = head.zip(its).drop(1).map { (name, cell) -> "$name $cell" }
                val says = (listOf(its[0]) + all).joinToString()
                Cell(its[column], cells, row, says = says.takeIf { column == 0 }, align = align)
            }
        }
    }

    Card {
        val room = with(density) { maxWidth.roundToPx() }
        val all = with(density) {
            widths.sum() + besideCell.roundToPx() * widths.lastIndex + inside.roundToPx() * 2
        }
        fun dp(width: Int) = with(density) { width.toDp() }
        if (all <= room) {
            val top = highest(widths)
            Row {
                widths.forEachIndexed { column, width ->
                    val more = if (column == 0) room - all else 0
                    val start = if (column == 0) inside else besideCell
                    val end = if (column == widths.lastIndex) inside else 0.dp
                    Column(column, dp(width + more), top, PaddingValues(start = start, end = end))
                }
            }
            return@Card
        }
        val first = minOf(dp(widths[0]), maxWidth * 0.45f)
        val top = highest(listOf(with(density) { first.roundToPx() }) + widths.drop(1))
        val sideways = rememberScrollState()
        val fade = maxWidth * 0.2f
        Row {
            Column(0, first, top, PaddingValues(start = inside, end = 4.dp))
            Row(
                Modifier.weight(1f).graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
                    .drawWithContent {
                        drawContent()
                        if (sideways.canScrollForward) drawRect(
                            Brush.horizontalGradient(
                                listOf(Color.Black, Color.Transparent), size.width - fade.toPx(), size.width
                            ),
                            blendMode = BlendMode.DstIn
                        )
                    }.horizontalScroll(sideways)
            ) {
                for (column in 1..widths.lastIndex) {
                    val end = if (column == widths.lastIndex) inside else 0.dp
                    Column(column, dp(widths[column]), top, PaddingValues(start = besideWideCell, end = end))
                }
            }
        }
    }
}
