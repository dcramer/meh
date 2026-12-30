package tools.meh.phone

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size as ComposeSize
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray
import org.json.JSONObject

private data class MarkdownRun(
    val text: String,
    val bold: Boolean = false,
    val italic: Boolean = false,
    val strike: Boolean = false,
    val code: Boolean = false,
    val link: String? = null
)

private data class MarkdownItem(
    val checked: Boolean?,
    val blocks: List<MarkdownBlock>
)

private sealed interface MarkdownBlock {
    data class Heading(val level: Int, val runs: List<MarkdownRun>) : MarkdownBlock
    data class Paragraph(val runs: List<MarkdownRun>) : MarkdownBlock
    data class ListBlock(val ordered: Boolean, val start: Int, val items: List<MarkdownItem>) : MarkdownBlock
    data class Code(val lang: String?, val text: String) : MarkdownBlock
    data class Quote(val blocks: List<MarkdownBlock>) : MarkdownBlock
    data class Table(
        val align: List<TextAlign>,
        val head: List<List<MarkdownRun>>,
        val rows: List<List<List<MarkdownRun>>>
    ) : MarkdownBlock
    data object Rule : MarkdownBlock
}

private fun parseBlocks(node: JSONObject): List<MarkdownBlock> {
    val array = node.optJSONArray("blocks")
    if (array != null) return parseBlockArray(array)
    val text = node.str("text")
    return if (text.isBlank()) emptyList() else listOf(MarkdownBlock.Paragraph(listOf(MarkdownRun(text))))
}

private fun parseBlockArray(array: JSONArray): List<MarkdownBlock> = buildList(array.length()) {
    for (i in 0 until array.length()) {
        val obj = array.optJSONObject(i) ?: continue
        parseBlock(obj)?.let(::add)
    }
}

private fun parseBlock(obj: JSONObject): MarkdownBlock? = when (obj.str("kind")) {
    "heading" -> MarkdownBlock.Heading(
        level = obj.optInt("level", 1).coerceIn(1, 6),
        runs = parseRuns(obj.optJSONArray("runs"))
    )
    "paragraph" -> MarkdownBlock.Paragraph(parseRuns(obj.optJSONArray("runs")))
    "list" -> {
        val itemsArray = obj.optJSONArray("items")
        val items = buildList {
            if (itemsArray != null) {
                for (i in 0 until itemsArray.length()) {
                    val item = itemsArray.optJSONObject(i) ?: continue
                    val checked = if (item.has("checked") && !item.isNull("checked")) item.optBoolean("checked") else null
                    val blocks = item.optJSONArray("blocks")?.let(::parseBlockArray).orEmpty()
                    add(MarkdownItem(checked, blocks))
                }
            }
        }
        MarkdownBlock.ListBlock(
            ordered = obj.bool("ordered"),
            start = obj.optInt("start", 1),
            items = items
        )
    }
    "code" -> MarkdownBlock.Code(
        lang = obj.str("lang").takeIf { it.isNotEmpty() },
        text = obj.str("text")
    )
    "quote" -> MarkdownBlock.Quote(obj.optJSONArray("blocks")?.let(::parseBlockArray).orEmpty())
    "table" -> {
        val align = obj.strings("align").map {
            when (it) {
                "center" -> TextAlign.Center
                "right" -> TextAlign.End
                else -> TextAlign.Start
            }
        }
        val head = parseRowCells(obj.optJSONArray("head"))
        val rowsArray = obj.optJSONArray("rows")
        val rows = buildList {
            if (rowsArray != null) {
                for (i in 0 until rowsArray.length()) {
                    add(parseRowCells(rowsArray.optJSONArray(i)))
                }
            }
        }
        MarkdownBlock.Table(align, head, rows)
    }
    "rule" -> MarkdownBlock.Rule
    else -> null
}

private fun parseRowCells(array: JSONArray?): List<List<MarkdownRun>> = buildList {
    if (array == null) return@buildList
    for (i in 0 until array.length()) {
        add(parseRuns(array.optJSONArray(i)))
    }
}

private fun parseRuns(array: JSONArray?): List<MarkdownRun> = buildList {
    if (array == null) return@buildList
    for (i in 0 until array.length()) {
        val obj = array.optJSONObject(i) ?: continue
        add(
            MarkdownRun(
                text = obj.str("text"),
                bold = obj.bool("bold"),
                italic = obj.bool("italic"),
                strike = obj.bool("strike"),
                code = obj.bool("code"),
                link = obj.str("link").takeIf { it.isNotEmpty() }
            )
        )
    }
}

@Composable
fun PanelMarkdown(gateway: Gateway, node: JSONObject) {
    val blocks = remember(node) { parseBlocks(node) }
    if (blocks.isEmpty()) return
    SelectionContainer {
        MarkdownBlocks(gateway, blocks, listDepth = 0, muted = false, compact = false)
    }
}

@Composable
private fun MarkdownBlocks(
    gateway: Gateway,
    blocks: List<MarkdownBlock>,
    listDepth: Int,
    muted: Boolean,
    compact: Boolean
) {
    Column(Modifier.fillMaxWidth()) {
        blocks.forEachIndexed { index, block ->
            if (index > 0) {
                Spacer(Modifier.height(betweenBlocks(blocks[index - 1], block, compact)))
            }
            MarkdownBlockView(gateway, block, listDepth, muted)
        }
    }
}

private fun betweenBlocks(before: MarkdownBlock, next: MarkdownBlock, compact: Boolean): Dp = when {
    next is MarkdownBlock.Heading -> if (next.level <= 2) 18.dp else 14.dp
    before is MarkdownBlock.Heading -> 6.dp
    before is MarkdownBlock.Rule || next is MarkdownBlock.Rule -> 14.dp
    before is MarkdownBlock.Paragraph && next is MarkdownBlock.ListBlock -> if (compact) 6.dp else 8.dp
    else -> if (compact) 8.dp else 12.dp
}

@Composable
private fun MarkdownBlockView(
    gateway: Gateway,
    block: MarkdownBlock,
    listDepth: Int,
    muted: Boolean
) {
    val look = LocalLook.current
    when (block) {
        is MarkdownBlock.Heading -> {
            val size = when (block.level) {
                1 -> 19.sp
                2 -> 17.sp
                3 -> 15.5.sp
                4 -> 15.sp
                else -> 14.sp
            }
            val lineHeight = when (block.level) {
                1 -> 24.sp
                2 -> 22.sp
                else -> 21.sp
            }
            val color = if (muted || block.level >= 6) look.quiet else look.text
            Column(Modifier.fillMaxWidth()) {
                Text(
                    text = buildRuns(gateway, block.runs, size, FontWeight.SemiBold, color, look),
                    modifier = Modifier.fillMaxWidth().semantics { heading() },
                    style = Type.sans(size, FontWeight.SemiBold).copy(lineHeight = lineHeight),
                    color = color
                )
                if (block.level <= 2 && listDepth == 0) {
                    Spacer(Modifier.height(if (block.level == 1) 6.dp else 5.dp))
                    Box(Modifier.fillMaxWidth().height(1.dp).background(look.line))
                }
            }
        }
        is MarkdownBlock.Paragraph -> {
            val color = if (muted) look.quiet else look.text
            Text(
                text = buildRuns(gateway, block.runs, Size.body, FontWeight.Normal, color, look),
                modifier = Modifier.fillMaxWidth(),
                style = Type.reading.copy(lineHeight = 22.5.sp),
                color = color
            )
        }
        is MarkdownBlock.ListBlock -> {
            Column(
                Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(if (listDepth == 0) 6.dp else 4.dp)
            ) {
                block.items.forEachIndexed { index, item ->
                    MarkdownListItemView(
                        gateway = gateway,
                        ordered = block.ordered,
                        number = block.start + index,
                        item = item,
                        depth = listDepth,
                        muted = muted
                    )
                }
            }
        }
        is MarkdownBlock.Code -> MarkdownCodeBlock(block.lang, block.text)
        is MarkdownBlock.Quote -> {
            Box(
                Modifier.fillMaxWidth()
                    .drawBehind {
                        val barWidth = 2.5.dp.toPx()
                        val inset = 2.dp.toPx()
                        drawRoundRect(
                            color = look.faint,
                            topLeft = Offset(0f, inset),
                            size = ComposeSize(barWidth, (size.height - inset * 2).coerceAtLeast(0f)),
                            cornerRadius = CornerRadius(barWidth / 2, barWidth / 2)
                        )
                    }
                    .padding(start = 14.dp, top = 2.dp, bottom = 2.dp)
            ) {
                MarkdownBlocks(gateway, block.blocks, listDepth, muted = true, compact = true)
            }
        }
        is MarkdownBlock.Table -> MarkdownTableView(gateway, block)
        MarkdownBlock.Rule -> Box(Modifier.fillMaxWidth().height(1.dp).background(look.line))
    }
}

@Composable
private fun MarkdownListItemView(
    gateway: Gateway,
    ordered: Boolean,
    number: Int,
    item: MarkdownItem,
    depth: Int,
    muted: Boolean
) {
    val look = LocalLook.current
    val itemMuted = muted || item.checked == true
    val checked = item.checked
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.Top
    ) {
        when {
            checked != null -> TaskBox(
                checked = checked,
                modifier = Modifier.padding(top = 3.dp.grown)
            )
            ordered -> Text(
                text = "$number.",
                modifier = Modifier.widthIn(min = 18.dp.grown).padding(top = 1.dp.grown),
                style = Type.figures,
                color = look.quiet,
                textAlign = TextAlign.End
            )
            else -> Box(
                Modifier.width(14.dp).height(22.dp.grown).clearAndSetSemantics {},
                contentAlignment = Alignment.Center
            ) {
                Canvas(Modifier.size(5.dp)) {
                    if (depth % 2 == 0) {
                        drawCircle(color = look.quiet)
                    } else {
                        drawCircle(color = look.quiet, style = Stroke(width = 1.2.dp.toPx()))
                    }
                }
            }
        }
        Box(Modifier.weight(1f)) {
            MarkdownBlocks(gateway, item.blocks, listDepth = depth + 1, muted = itemMuted, compact = true)
        }
    }
}

@Composable
private fun TaskBox(checked: Boolean, modifier: Modifier = Modifier) {
    val look = LocalLook.current
    val label = if (checked) "Completed" else "Not completed"
    Canvas(modifier.size(15.dp).semantics { contentDescription = label }) {
        val radius = CornerRadius(4.dp.toPx(), 4.dp.toPx())
        if (checked) {
            drawRoundRect(color = look.quiet, cornerRadius = radius)
            val tick = Path().apply {
                moveTo(size.width * 0.24f, size.height * 0.52f)
                lineTo(size.width * 0.43f, size.height * 0.71f)
                lineTo(size.width * 0.77f, size.height * 0.31f)
            }
            drawPath(
                path = tick,
                color = look.ink,
                style = Stroke(width = 1.6.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
            )
        } else {
            drawRoundRect(
                color = look.faint,
                cornerRadius = radius,
                style = Stroke(width = 1.4.dp.toPx())
            )
        }
    }
}

@Composable
private fun MarkdownCodeBlock(lang: String?, text: String) {
    val look = LocalLook.current
    Column(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(Rounded.control))
            .background(look.panel)
    ) {
        if (!lang.isNullOrEmpty()) {
            Text(
                text = lang,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                style = Type.mono(Size.note),
                color = look.quiet
            )
            Box(Modifier.fillMaxWidth().height(1.dp).background(look.line))
        }
        Box(
            Modifier.fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(12.dp)
        ) {
            Text(
                text = text,
                style = Type.mono(13.sp).copy(lineHeight = 19.sp),
                color = look.code,
                softWrap = false
            )
        }
    }
}

@Composable
private fun MarkdownTableView(gateway: Gateway, table: MarkdownBlock.Table) {
    val look = LocalLook.current
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer()
    val cols = table.head.size
    if (cols == 0) return

    val headStyle = Type.sans(Size.control, FontWeight.SemiBold)
    val cellStyle = Type.control

    val headTexts = remember(table, look) {
        table.head.map { buildRuns(gateway, it, Size.control, FontWeight.SemiBold, look.quiet, look) }
    }
    val rowTexts = remember(table, look) {
        table.rows.map { row ->
            row.map { buildRuns(gateway, it, Size.control, FontWeight.Normal, look.text, look) }
        }
    }

    val colWidths = remember(headTexts, rowTexts, density) {
        List(cols) { col ->
            val maxHead = headTexts.getOrNull(col)?.let {
                measurer.measure(it, headStyle, softWrap = false).size.width
            } ?: 0
            val maxCell = rowTexts.maxOfOrNull { row ->
                row.getOrNull(col)?.let {
                    measurer.measure(it, cellStyle, softWrap = false).size.width
                } ?: 0
            } ?: 0
            val rawDp = with(density) { maxOf(maxHead, maxCell).toDp() } + 24.dp
            rawDp.coerceIn(56.dp, 260.dp)
        }
    }

    val totalWidth = colWidths.fold(0.dp) { acc, w -> acc + w }

    BoxWithConstraints(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(Rounded.control))
            .background(look.panel)
    ) {
        val tableWidth = maxOf(totalWidth, maxWidth)
        Column(
            Modifier.fillMaxWidth()
                .horizontalScroll(rememberScrollState())
        ) {
            Row(Modifier.width(tableWidth)) {
                headTexts.forEachIndexed { col, text ->
                    val align = table.align.getOrElse(col) { TextAlign.Start }
                    Text(
                        text = text,
                        modifier = Modifier.width(colWidths[col]).padding(horizontal = 12.dp, vertical = 8.dp),
                        style = headStyle,
                        color = look.quiet,
                        textAlign = align
                    )
                }
            }
            Box(Modifier.width(tableWidth).height(1.dp).background(look.line))
            rowTexts.forEachIndexed { rowIndex, row ->
                if (rowIndex > 0) {
                    Box(Modifier.width(tableWidth).height(1.dp).background(look.line.copy(alpha = 0.6f)))
                }
                Row(Modifier.width(tableWidth)) {
                    row.forEachIndexed { col, text ->
                        val align = table.align.getOrElse(col) { TextAlign.Start }
                        val width = colWidths.getOrElse(col) { 56.dp }
                        Text(
                            text = text,
                            modifier = Modifier.width(width).padding(horizontal = 12.dp, vertical = 8.dp),
                            style = cellStyle,
                            color = look.text,
                            textAlign = align
                        )
                    }
                }
            }
        }
    }
}

private fun buildRuns(
    gateway: Gateway,
    runs: List<MarkdownRun>,
    size: TextUnit,
    baseWeight: FontWeight,
    color: Color,
    look: Look
): AnnotatedString = buildAnnotatedString {
    for (run in runs) {
        val weight = if (run.bold || baseWeight == FontWeight.SemiBold) FontWeight.SemiBold else baseWeight
        val italic = if (run.italic) FontStyle.Italic else FontStyle.Normal
        val codeSize = (size.value * 0.92f).coerceAtLeast(Size.note.value).sp
        val runColor = when {
            run.code && run.link == null -> if (color == look.quiet) look.quiet else look.code
            else -> color
        }
        val decoration = when {
            run.strike && run.link != null -> TextDecoration.combine(
                listOf(TextDecoration.LineThrough, TextDecoration.Underline)
            )
            run.strike -> TextDecoration.LineThrough
            run.link != null -> TextDecoration.Underline
            else -> TextDecoration.None
        }
        val style = SpanStyle(
            color = runColor,
            fontSize = if (run.code) codeSize else size,
            fontWeight = weight,
            fontStyle = italic,
            fontFamily = if (run.code) Face.mono else Face.sans,
            background = if (run.code) look.raise else Color.Unspecified,
            textDecoration = decoration
        )
        val url = run.link
        if (url != null) {
            withLink(
                LinkAnnotation.Clickable(url, TextLinkStyles(style)) {
                    gateway.ask("open_link", "url" to url)
                }
            ) {
                withStyle(style) { append(run.text) }
            }
        } else {
            withStyle(style) { append(run.text) }
        }
    }
}
