package tools.meh.phone

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private val between = 11.dp
private val besideRow = 12.dp

@Composable
fun choiceRowHeight() = 46.dp.grown

@Composable
fun ChoiceMarkView(mark: JSONObject?, size: Dp = 18.dp, color: Color = LocalLook.current.quiet) {
    val projectIcon = remember(mark) { mark?.typedOrNull<ProjectIcon>("project_icon") }
    if (projectIcon != null) {
        ProjectIconView(projectIcon, size)
    } else if (mark?.has("of") == true) {
        Bars(mark.getInt("full"), mark.getInt("of"), color, Modifier.size(size))
    } else {
        Icon(mark?.str("icon").orEmpty(), size, color)
    }
}

@Composable
private fun Bars(full: Int, of: Int, color: Color, modifier: Modifier) {
    Canvas(modifier) {
        val wide = size.width / 8
        repeat(of) { at ->
            val part = at.toFloat() / (of - 1).coerceAtLeast(1)
            val high = size.height * (0.25f + 0.55f * part)
            drawRoundRect(
                color, Offset((size.width - wide) * part, size.height * 0.9f - high),
                size.copy(wide, high), CornerRadius(wide / 2), alpha = if (at < full) 1f else 0.35f
            )
        }
    }
}

@Composable
private fun ChoiceButton(
    said: String,
    inset: Dp,
    ground: Color = Color.Transparent,
    enabled: Boolean = true,
    isChosen: Boolean? = null,
    wraps: Boolean = false,
    action: () -> Unit,
    content: @Composable RowScope.() -> Unit
) {
    val row = choiceRowHeight()
    val height = if (wraps) Modifier.heightIn(min = row) else Modifier.height(row)
    Box(
        Modifier.fillMaxWidth().then(height).press(enabled, action = action).semantics {
            contentDescription = said
            if (isChosen != null) selected = isChosen
        }.background(ground, RoundedCornerShape(Rounded.card)),
        contentAlignment = Alignment.Center
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = inset, vertical = if (wraps) 3.dp else 0.dp).clearAndSetSemantics {},
            horizontalArrangement = Arrangement.spacedBy(between),
            verticalAlignment = Alignment.CenterVertically,
            content = content
        )
    }
}

@Composable
fun ChoiceRow(
    choice: JSONObject, ground: Color, inset: Dp = besideRow, inThread: Boolean = false, action: () -> Unit
) {
    val look = LocalLook.current
    val name = choice.str("name")
    val says = choice.str("says")
    val isChosen = choice.bool("is_chosen")
    val isRefused = choice.bool("is_refused")
    ChoiceButton(
        listOf(name, says).filter { it.isNotEmpty() }.joinToString(), inset,
        if (isChosen) ground else Color.Transparent, !isRefused, isChosen, inThread, action
    ) {
        val mark = if (isChosen) look.text else look.quiet
        val its = choice.obj("mark")
        if (its != null && (inThread || its.has("project_icon") || its.has("of") || !its.isNull("icon"))) {
            ChoiceMarkView(its, color = if (isRefused) mark.copy(alpha = 0.6f) else mark)
        }
        NameAndMore(name, says, if (isRefused) look.quiet else look.text, Modifier.weight(1f), wraps = inThread)
        if (isChosen) Icon("check", 14.dp)
    }
}

@Composable
private fun NameAndMore(
    name: String, says: String, color: Color, modifier: Modifier, isBelow: Boolean = false, wraps: Boolean = false
) {
    val most = if (wraps) 3 else 1
    val quiet = LocalLook.current.quiet
    Layout({
        Text(name, style = Type.threadTitle, color = color, maxLines = most, overflow = TextOverflow.Ellipsis)
        Text(says, style = Type.reading, color = quiet, maxLines = 1)
        Text(says, style = Type.note, color = quiet, maxLines = most, overflow = TextOverflow.Ellipsis)
    }, modifier) { (title, beside, below), space ->
        val width = space.maxWidth
        val wide = title.maxIntrinsicWidth(Constraints.Infinity) + beside.maxIntrinsicWidth(Constraints.Infinity)
        val isBeside = says.isEmpty() || !isBelow && wide + between.roundToPx() <= width
        val loose = Constraints(maxWidth = width)
        val top = title.measure(loose)
        val more = (if (isBeside) beside else below).measure(loose)
        val height = if (isBeside) maxOf(top.height, more.height) else top.height + 1.dp.roundToPx() + more.height
        layout(width, height) {
            top.place(0, if (isBeside) (height - top.height) / 2 else 0)
            if (isBeside) more.place(width - more.width, (height - more.height) / 2)
            else more.place(0, height - more.height)
        }
    }
}

@Composable
fun ChoiceLine(mark: JSONObject?, name: String, says: String, inset: Dp = besideRow, action: () -> Unit) {
    val look = LocalLook.current
    ChoiceButton(listOf(name, says).filter { it.isNotEmpty() }.joinToString(), inset, action = action) {
        ChoiceMarkView(mark)
        Text(name, style = Type.threadTitle, color = look.text, maxLines = 1)
        Text(
            says, Modifier.weight(1f), style = Type.reading, color = look.quiet, textAlign = TextAlign.End,
            maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        Icon("chevron-right", 14.dp)
    }
}

@Composable
fun CardLine(
    name: String, says: String = "", opens: Boolean = false, isBelow: Boolean = false, enabled: Boolean = true,
    mark: @Composable () -> Unit, action: () -> Unit
) {
    ChoiceButton(listOf(name, says).filter { it.isNotEmpty() }.joinToString(), besideRow, enabled = enabled, wraps = true, action = action) {
        mark()
        NameAndMore(name, says, LocalLook.current.text, Modifier.weight(1f), isBelow, wraps = true)
        if (opens) Icon("chevron-right", 14.dp)
    }
}

@Composable
fun ChoiceHead(name: String, closes: Boolean, action: () -> Unit) {
    ChoiceButton(if (closes) "$name, close" else "$name, back", besideRow, action = action) {
        Icon(if (closes) "x" else "chevron-left", 18.dp)
        Text(name, Modifier.weight(1f), style = Type.sans(Size.threadTitle, FontWeight.SemiBold), color = LocalLook.current.text)
    }
}
