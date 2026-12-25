package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import kotlin.math.ceil

private val beside = 18.dp
private val line = 20.dp
private val toButtons = 2.dp

@Composable
fun TypeBox(
    gateway: Gateway,
    draft: String,
    project: String?,
    prompt: String,
    most: Int?,
    skillsAbove: Rect,
    focus: FocusRequester,
    act: @Composable () -> Unit
) {
    val look = LocalLook.current
    val talkSize = LocalTalkSize.current
    val keyboard = LocalSoftwareKeyboardController.current
    val drawn = drawn(gateway.drafts[draft].orEmpty())
    val text = rememberTextMeasurer()
    Layout(
        content = {
            MessageField(gateway, draft, project, prompt, most, drawn, skillsAbove, focus)
            if (gateway.offersGoal(draft)) {
                val isOn = gateway.goals[draft] == true
                IconButton("target", if (isOn) "This is the goal" else "Make this the goal", isOn) {
                    gateway.setGoal(draft, !isOn)
                }
            }
            AttachButton(gateway, draft)
            act()
        },
        modifier = Modifier.fillMaxWidth().background(look.raise, RoundedCornerShape(talkSize.height / 2))
            .pointerInput(focus, keyboard) {
                detectTapGestures {
                    focus.requestFocus()
                    keyboard?.show()
                }
            }
    ) { all, space ->
        val field = all.first()
        val beforeActs = all.subList(1, all.size - 1).map { it.measure(Constraints()) }
        val acts = all.last().measure(Constraints())
        val edge = talkSize.around.roundToPx()
        val left = beside.roundToPx()
        val oneLine = (space.maxWidth - left - edge - beforeActs.sumOf { it.width } - acts.width).coerceAtLeast(1)
        val written = text.measure(drawn.text, Type.reading, constraints = Constraints(maxWidth = oneLine))
        val oneHigh = ceil(written.getLineBottom(0)).toInt()
        val top = ((talkSize.height - line) / 2).roundToPx()
        val rest = top + toButtons.roundToPx() + acts.height + edge
        val room = if (space.hasBoundedHeight) (space.maxHeight - rest).coerceAtLeast(0) else Constraints.Infinity
        val isTall = written.lineCount > 1 && room >= oneHigh
        val words = if (isTall) {
            val width = (space.maxWidth - left * 2).coerceAtLeast(1)
            field.measure(Constraints(minWidth = width, maxWidth = width, maxHeight = room))
        } else {
            field.measure(Constraints(minWidth = oneLine, maxWidth = oneLine, maxHeight = oneHigh))
        }
        val height = if (isTall) words.height + rest else talkSize.height.roundToPx()
        layout(space.maxWidth, height) {
            words.place(left, if (isTall) top else (height - words.height) / 2)
            val right = space.maxWidth - edge - acts.width
            acts.place(right, height - edge - acts.height)
            var x = if (isTall) edge else right
            for (one in beforeActs.reversed()) {
                if (!isTall) x -= one.width
                one.place(x, height - edge - one.height)
                if (isTall) x += one.width
            }
        }
    }
}
