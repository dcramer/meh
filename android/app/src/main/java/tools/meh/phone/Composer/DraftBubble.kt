package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private const val widest = 0.8f
private const val line = 22.5f

@Composable
fun YourWords(words: String, most: Int?, modifier: Modifier, correct: () -> Unit) {
    val look = LocalLook.current
    val shown = withMentionNames(words)
    BoxWithConstraints(modifier.fillMaxWidth(), contentAlignment = Alignment.BottomEnd) {
        val highest = if (most == null) Dp.Infinity else (most * line).dp + Bubble.over * 2
        Text(
            shown,
            Modifier.widthIn(max = maxWidth * widest).heightIn(max = highest)
                .clip(RoundedCornerShape(Bubble.corner)).background(look.raise2)
                .press(action = correct)
                .semantics { contentDescription = "Your message, not sent yet: ${shown.text}" }
                .verticalScroll(rememberScrollState(), reverseScrolling = true)
                .padding(horizontal = Bubble.side, vertical = Bubble.over).clearAndSetSemantics {},
            style = Type.reading.copy(lineHeight = line.sp), color = look.quiet
        )
    }
}
