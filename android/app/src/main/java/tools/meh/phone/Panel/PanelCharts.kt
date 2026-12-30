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
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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
    val fade = minOf(size.height, 76.dp.toPx())
    var previous: Offset? = null
    for (index in points.indices) {
        val at = placed(points, index)
        if (at != null) {
            val start = previous
            if (start != null) {
                hatchBelow(start, at, size.height, color, fade)
                line.lineTo(at.x, at.y)
            } else {
                line.moveTo(at.x, at.y)
                line.lineTo(at.x + 0.01f, at.y)
            }
        }
        previous = at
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
    words: String, style: TextStyle, height: Dp, says: String? = null, align: TextAlign = TextAlign.Start
) {
    val said = if (says == null) Modifier.clearAndSetSemantics {} else Modifier.clearAndSetSemantics { contentDescription = says }
    Box(Modifier.height(height).then(said), contentAlignment = Alignment.CenterStart) {
        Text(
            words, Modifier.fillMaxWidth(), style = style, color = LocalLook.current.text, textAlign = align,
            maxLines = 1, overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
fun PanelShares(node: JSONObject) {
    val look = LocalLook.current
    val shares = node.rows("shares")
    val isLarge = LocalDensity.current.fontScale > 1f
    val high = 32.dp.grown
    Card {
        if (isLarge) {
            Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                for (its in shares) {
                    val label = its.str("label")
                    val says = its.str("says")
                    val share = its.optDouble("share", 0.0).toFloat()
                    val end = RoundedCornerShape(topEnd = 4.dp, bottomEnd = 4.dp)
                    Column(
                        Modifier.fillMaxWidth().clearAndSetSemantics { contentDescription = "$label, $says" },
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        BesideOrBelow(
                            spacing = 10.dp,
                            first = { Text(label, style = Type.control, color = look.text) },
                            second = { Text(says, style = Type.figures, color = look.text) }
                        )
                        Box(Modifier.fillMaxWidth().height(12.dp)) {
                            Spacer(Modifier.widthIn(min = 2.dp).fillMaxWidth(share).fillMaxHeight().hatchBar(look.ring, end))
                        }
                    }
                }
            }
        } else {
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
                        Spacer(Modifier.widthIn(min = 2.dp).fillMaxWidth(share).height(12.dp).hatchBar(look.ring, end))
                    }
                }
                Column(Modifier.widthIn(min = 46.dp).width(IntrinsicSize.Max)) {
                    for (its in shares) Cell(its.str("says"), Type.figures, high, align = TextAlign.End)
                }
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

fun panelToneColor(tone: String, look: Look): Color = when (tone) {
    "good" -> look.added
    "warn" -> look.needsYou
    "bad" -> look.failed
    else -> look.quiet
}

private fun chartSeriesColor(index: Int, tone: String, look: Look): Color = when (tone) {
    "good" -> look.added
    "warn" -> look.needsYou
    "bad" -> look.failed
    else -> when (index) {
        0 -> look.needsYou
        1 -> look.news
        2 -> look.failed
        3 -> look.added
        else -> look.quiet
    }
}

@Composable
fun PanelStats(node: JSONObject) {
    val look = LocalLook.current
    val stats = remember(node) { node.rows("stats") }
    if (stats.isEmpty()) return
    val cols = when {
        stats.size <= 2 -> stats.size
        stats.size == 3 -> 3
        else -> 2
    }
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Rounded.popup)).background(look.line),
        verticalArrangement = Arrangement.spacedBy(1.dp)
    ) {
        for (row in stats.chunked(cols)) {
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                for (stat in row) {
                    val tone = stat.str("tone")
                    val detail = stat.str("detail")
                    val hasTone = tone == "good" || tone == "warn" || tone == "bad"
                    val valueColor = if (detail.isEmpty() && hasTone) panelToneColor(tone, look) else look.text
                    val detailColor = if (hasTone) panelToneColor(tone, look) else look.quiet
                    Column(
                        Modifier.weight(1f).fillMaxHeight().background(look.panel).padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(3.dp)
                    ) {
                        Text(stat.str("label"), style = Type.note, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            stat.str("value"),
                            style = Type.figures.copy(fontSize = 20.sp, fontWeight = FontWeight.SemiBold),
                            color = valueColor,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                        if (detail.isNotEmpty()) {
                            Text(
                                detail,
                                style = Type.figures.copy(fontSize = Size.note),
                                color = detailColor,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }
            }
        }
    }
}

private class ChartSeriesData(node: JSONObject) {
    val label = node.str("label")
    val tone = node.str("tone")
    val points: List<Float?> = node.optJSONArray("points").let { arr ->
        List(arr?.length() ?: 0) { if (arr == null || arr.isNull(it)) null else arr.optDouble(it).toFloat() }
    }
    val values = node.strings("values")
}

private class ChartMarkerData(node: JSONObject) {
    val at = node.optInt("at", -1)
    val label = node.str("label")
    val detail = node.str("detail")
}

private class ChartXTickData(node: JSONObject) {
    val position = node.optDouble("position", 0.0).toFloat()
    val label = node.str("label")
}

@Composable
fun PanelChart(node: JSONObject) {
    val look = LocalLook.current
    val label = node.str("label")
    val labels = remember(node) { node.strings("labels") }
    val yTicks = remember(node) { node.strings("y_ticks") }
    val xTicks = remember(node) { node.rows("x_ticks").map(::ChartXTickData) }
    val series = remember(node) { node.rows("series").map(::ChartSeriesData) }
    val markers = remember(node) { node.rows("markers").map(::ChartMarkerData) }
    val last = node.optInt("last", (labels.size - 1).coerceAtLeast(0))
    var selected by rememberSaveable(label, labels.size) { mutableIntStateOf(last) }
    val active = selected.coerceIn(0, (labels.size - 1).coerceAtLeast(0))
    fun reads(index: Int) {
        if (labels.isNotEmpty()) selected = index.coerceIn(labels.indices)
    }

    val readout = remember(active, labels, series, markers) {
        val parts = mutableListOf<String>()
        labels.getOrNull(active)?.takeIf { it.isNotEmpty() }?.let { parts.add(it) }
        for (s in series) {
            s.values.getOrNull(active)?.let { value ->
                parts.add(if (s.label.isEmpty()) value else "${s.label} $value")
            }
        }
        for (m in markers) {
            if (m.at == active) {
                parts.add(if (m.detail.isEmpty()) m.label else "${m.label}: ${m.detail}")
            }
        }
        parts.joinToString(" · ")
    }

    val finger = Modifier.pointerInput(labels.size) {
        fun readsX(x: Float) = reads((x / size.width.coerceAtLeast(1) * labels.size).toInt())
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            val slid = awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() }
            if (slid == null) {
                val up = currentEvent.changes.find { it.id == down.id && it.changedToUp() } ?: return@awaitEachGesture
                if ((up.position - down.position).getDistance() < viewConfiguration.touchSlop) readsX(up.position.x)
                return@awaitEachGesture
            }
            readsX(slid.position.x)
            horizontalDrag(slid.id) {
                readsX(it.position.x)
                it.consume()
            }
        }
    }

    val semantics = Modifier.clearAndSetSemantics {
        contentDescription = label.ifEmpty { "Chart" }
        stateDescription = readout
        if (labels.size > 1) {
            progressBarRangeInfo = ProgressBarRangeInfo(active.toFloat(), 0f..labels.lastIndex.toFloat(), (labels.size - 2).coerceAtLeast(0))
            setProgress { reads(it.roundToInt()); true }
        }
    }

    Card {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (label.isNotEmpty() || series.any { it.label.isNotEmpty() }) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    if (label.isNotEmpty()) {
                        Text(
                            label,
                            Modifier.weight(1f, fill = false),
                            style = Type.sans(Size.control, FontWeight.Medium),
                            color = look.text,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                        series.forEachIndexed { index, s ->
                            if (s.label.isNotEmpty()) {
                                Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Box(Modifier.size(10.dp, 2.dp).background(chartSeriesColor(index, s.tone, look), CircleShape))
                                    Text(s.label, style = Type.note, color = look.quiet, maxLines = 1)
                                }
                            }
                        }
                    }
                }
            }
            if (readout.isNotEmpty()) {
                Text(
                    readout,
                    Modifier.clearAndSetSemantics {},
                    style = Type.figures.copy(fontSize = Size.note),
                    color = look.quiet,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis
                )
            }
            val yAxisWidth = 52.dp.grown
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Canvas(Modifier.weight(1f).height(148.dp).then(semantics).then(finger)) {
                    val count = labels.size.coerceAtLeast(1)
                    val step = size.width / count
                    val top = 6.dp.toPx()
                    val bottom = size.height - 6.dp.toPx()
                    val mid = (top + bottom) / 2f
                    val gridStroke = 1.dp.toPx()
                    for (y in listOf(top, mid, bottom)) {
                        drawLine(look.line, Offset(0f, y), Offset(size.width, y), strokeWidth = gridStroke)
                    }
                    val guideX = step * (active + 0.5f)
                    series.forEachIndexed { index, s ->
                        val color = chartSeriesColor(index, s.tone, look)
                        val strokeWidth = (if (index == 0) 1.8f else 1.5f).dp.toPx()
                        val path = Path()
                        var previous: Offset? = null
                        s.points.forEachIndexed { at, share ->
                            if (share != null) {
                                val x = step * (at + 0.5f)
                                val y = bottom - share * (bottom - top)
                                val point = Offset(x, y)
                                val start = previous
                                if (start != null) {
                                    if (index == 0) hatchBelow(start, point, bottom, color)
                                    path.lineTo(x, y)
                                } else {
                                    path.moveTo(x, y)
                                    path.lineTo(x + 0.01f, y)
                                }
                                previous = point
                            } else {
                                previous = null
                            }
                        }
                        if (index == 0) {
                            val dashEffect = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 3.dp.toPx()))
                            for (m in markers) {
                                if (m.at in 0 until count) {
                                    val x = step * (m.at + 0.5f)
                                    drawLine(look.quiet, Offset(x, top + 3.dp.toPx()), Offset(x, bottom), strokeWidth = gridStroke, pathEffect = dashEffect)
                                    drawCircle(look.quiet, 2.5.dp.toPx(), Offset(x, top))
                                }
                            }
                            drawLine(look.quiet.copy(alpha = 0.35f), Offset(guideX, top), Offset(guideX, bottom), strokeWidth = gridStroke)
                        }
                        drawPath(path, color, style = Stroke(strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round))
                        s.points.getOrNull(active)?.let { share ->
                            val y = bottom - share * (bottom - top)
                            drawCircle(color, 3.5.dp.toPx(), Offset(guideX, y))
                        }
                    }
                }
                if (yTicks.size == 3) {
                    Column(
                        Modifier.width(yAxisWidth).height(148.dp),
                        verticalArrangement = Arrangement.SpaceBetween,
                        horizontalAlignment = Alignment.End
                    ) {
                        val tickStyle = Type.code.copy(fontSize = 11.sp)
                        Text(yTicks[2], style = tickStyle, color = look.quiet, maxLines = 1)
                        Text(yTicks[1], style = tickStyle, color = look.quiet, maxLines = 1)
                        Text(yTicks[0], style = tickStyle, color = look.quiet, maxLines = 1)
                    }
                }
            }
            if (xTicks.isNotEmpty()) {
                val tickStyle = Type.code.copy(fontSize = 11.sp)
                Layout(
                    modifier = Modifier.fillMaxWidth().padding(end = if (yTicks.size == 3) yAxisWidth + 8.dp else 0.dp),
                    content = {
                        for (tick in xTicks) {
                            Text(tick.label, style = tickStyle, color = look.quiet, maxLines = 1)
                        }
                    }
                ) { measurables, constraints ->
                    val loose = constraints.copy(minWidth = 0, minHeight = 0)
                    val placeables = measurables.map { it.measure(loose) }
                    val height = placeables.maxOfOrNull { it.height } ?: 0
                    val width = constraints.maxWidth
                    layout(width, height) {
                        placeables.forEachIndexed { index, placeable ->
                            val pos = xTicks.getOrNull(index)?.position ?: 0f
                            val x = (width * pos - placeable.width / 2f).roundToInt()
                                .coerceIn(0, (width - placeable.width).coerceAtLeast(0))
                            placeable.place(x, 0)
                        }
                    }
                }
            }
        }
    }
}
