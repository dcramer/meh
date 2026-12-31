package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

data class DiffLine(val number: Int?, val sign: String, val text: String)

private val hunk = Regex("""@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)""")

fun parseDiff(text: String): List<DiffLine> = buildList {
    var old = 0
    var new = 0
    var inside = false
    for (line in text.lineSequence()) {
        if (line.startsWith("@@")) {
            val (before, after, context) = hunk.matchEntire(line)?.destructured ?: continue
            old = before.toIntOrNull() ?: 0
            new = after.toIntOrNull() ?: 0
            if (inside || context.isNotEmpty()) add(DiffLine(null, "", context))
            inside = true
        } else if (inside) {
            when (line.firstOrNull()) {
                '+' -> add(DiffLine(new++, "+", line.drop(1)))
                '-' -> add(DiffLine(old++, "−", line.drop(1)))
                ' ' -> {
                    add(DiffLine(new++, "", line.drop(1)))
                    old++
                }
            }
        }
    }
}

fun LazyListScope.diffLines(lines: List<DiffLine>, ground: Color) {
    if (lines.isEmpty()) {
        item {
            Text(
                "There are no lines to show.", Modifier.fillMaxWidth().background(ground).padding(12.dp),
                style = Type.control, color = LocalLook.current.quiet
            )
        }
    }
    val digits = lines.maxOfOrNull { it.number ?: 0 }?.toString()?.length ?: 1
    items(lines) { line ->
        val look = LocalLook.current
        when {
            line.number == null -> Text(
                line.text.ifEmpty { " " },
                Modifier.fillMaxWidth().background(look.raise).padding(horizontal = 12.dp, vertical = 4.dp),
                style = Type.mono(Size.fine), color = look.faint, maxLines = 1, overflow = TextOverflow.Ellipsis
            )
            line.sign == "+" -> CodeLine(line.number, line.text, look.addedRow, line.sign, look.text, look.added, digits)
            line.sign == "−" -> CodeLine(line.number, line.text, look.removedRow, line.sign, look.text, look.removed, digits)
            else -> CodeLine(line.number, line.text, ground, line.sign, look.code, digits = digits)
        }
    }
}

@Composable
fun CodeLine(
    number: Int,
    text: String,
    ground: Color,
    sign: String? = null,
    color: Color = LocalLook.current.code,
    accent: Color? = null,
    digits: Int = number.toString().length
) {
    val label = number.toString()
    val width = maxOf(34.dp, (maxOf(digits, label.length) * 7).dp.grown + 12.dp)
    val style = Type.mono(Size.note)
    Row(
        Modifier.fillMaxWidth()
            .background(ground)
            .drawBehind {
                if (accent != null) {
                    drawRect(color = accent, size = size.copy(width = 3.dp.toPx()))
                }
            }
            .padding(start = if (sign != null) 3.dp else 0.dp, end = 10.dp)
    ) {
        Text(
            label,
            Modifier.width(width).padding(start = 4.dp, top = 2.dp, bottom = 2.dp, end = 8.dp).alignByBaseline().clearAndSetSemantics {},
            style = Type.mono(Size.fine), maxLines = 1, color = accent ?: LocalLook.current.faint, textAlign = TextAlign.End
        )
        if (sign != null) {
            Text(sign, Modifier.width(14.dp.grown).padding(vertical = 2.dp).alignByBaseline(), style = style, color = accent ?: color)
        }
        SelectionContainer(Modifier.weight(1f).padding(vertical = 2.dp).alignByBaseline()) {
            Text(text.ifEmpty { " " }, style = style, lineHeight = 20.sp, color = color)
        }
    }
}

data class Counts(val added: Long, val removed: Long)

fun JSONObject.counts(): Counts? = optJSONArray("counts")?.takeIf { it.length() == 2 }?.let {
    Counts(it.optLong(0), it.optLong(1))
}

@Composable
fun LineCounts(counts: Counts) {
    val look = LocalLook.current
    Row(
        Modifier.clearAndSetSemantics { contentDescription = "${counts.added} added, ${counts.removed} removed" },
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Text("+${counts.added}", style = Type.mono(Size.note), color = look.added, maxLines = 1)
        Text("−${counts.removed}", style = Type.mono(Size.note), color = look.removed, maxLines = 1)
    }
}
