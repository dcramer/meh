package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size as Area
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.delay
import org.json.JSONObject

private val SHOWS_FOR = 4.seconds

@Composable
fun ThreadNews(gateway: Gateway, column: ReadingColumn) {
    gateway.savings.forEach { saving ->
        SavingBar(saving, column) { gateway.ask("stop_saving", "saving" to saving.getLong("id")) }
    }
    gateway.said?.let { said ->
        LaunchedEffect(said) {
            delay(SHOWS_FOR)
            gateway.said = null
        }
        ThreadBar(column) {
            Icon("check", modifier = Modifier.padding(top = 1.dp))
            Text(said.str("text"), Modifier.weight(1f), style = Type.control, color = LocalLook.current.text)
        }
    }
    gateway.trouble?.let { TroubleBar(it, column) { gateway.trouble = null } }
}

@Composable
fun ThreadBar(column: ReadingColumn, action: (() -> Unit)? = null, content: @Composable RowScope.() -> Unit) {
    val look = LocalLook.current
    val button = if (action != null) Modifier.press(action = action) else Modifier
    Row(
        Modifier.fillMaxWidth().padding(horizontal = column.besideGround).padding(top = 6.dp)
            .background(look.raise, RoundedCornerShape(Rounded.card))
            .then(button).heightIn(min = Size.row)
            .padding(horizontal = column.bleed, vertical = if (action == null) column.bleed else 0.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = if (action == null) Alignment.Top else Alignment.CenterVertically,
        content = content
    )
}

@Composable
private fun SavingBar(saving: JSONObject, column: ReadingColumn, stop: () -> Unit) {
    val look = LocalLook.current
    val name = saving.str("name")
    val part = saving.optDouble("part", 0.0).toFloat().coerceIn(0f, 1f)
    Row(
        Modifier.fillMaxWidth().padding(horizontal = column.besideGround).padding(top = 6.dp)
            .clip(RoundedCornerShape(Rounded.card)).background(look.raise)
            .drawWithContent {
                drawContent()
                val high = 3.dp.toPx()
                drawRect(look.quiet, Offset(0f, size.height - high), Area(size.width * part, high))
            }
            .padding(start = column.bleed),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon("download")
        Text(
            name, Modifier.weight(1f), style = Type.control, color = look.text,
            maxLines = 1, overflow = TextOverflow.MiddleEllipsis
        )
        Text(
            saving.str("words"), style = Type.note.copy(fontFeatureSettings = "tnum"),
            color = look.quiet, maxLines = 1
        )
        IconButton("x", "Stop saving $name", action = stop)
    }
}

@Composable
private fun TroubleBar(words: String, column: ReadingColumn, dismiss: () -> Unit) {
    ThreadBar(column) {
        Box(Modifier.weight(1f)) { FailedLine(words) }
        Text("Hide", Modifier.press(action = dismiss), style = Type.control, color = LocalLook.current.quiet)
    }
}
