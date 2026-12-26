package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun SpeechScreen(gateway: Gateway, back: () -> Unit, openWords: () -> Unit) {
    val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
    val words = gateway.state.rows("words")
    SettingsPage("Speech to text", back, spacing = 24.dp) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            SettingsGroup {
                for (engine in gateway.speech.engines) EngineRow(gateway.speech, engine)
            }
            Text(
                "Your voice never leaves this $device.", Modifier.padding(horizontal = 16.dp),
                style = Type.besideTitle, color = LocalLook.current.quiet
            )
        }
        RowGroup("Shared on gateway") {
            HubRow("book-open", "Names and words", if (words.isEmpty()) "" else words.size.toString(), openWords)
        }
    }
}

@Composable
private fun EngineRow(speech: Speech, engine: JSONObject) {
    val look = LocalLook.current
    val id = engine.str("engine")
    val isUsed = engine.bool("is_used")
    val state = engine.str("state")
    val picks = Modifier.press { speech.pick(id) }.semantics { selected = isUsed }
    Box(if (state.isEmpty()) picks else Modifier) {
        Panel(isUsed && state.isEmpty()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(engine.str("name"), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                    Text(engine.str("line"), style = Type.control, color = if (state == "failed") look.failed else look.quiet)
                }
                Row(
                    Modifier.height(40.dp).wrapContentHeight(unbounded = true),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) { Controls(speech, engine, state, isUsed) }
            }
        }
    }
}

@Composable
private fun Controls(speech: Speech, engine: JSONObject, state: String, isUsed: Boolean) {
    val look = LocalLook.current
    val id = engine.str("engine")
    when (state) {
        "waits" -> PlainButton("Download now") { speech.pick(id, anyway = true) }
        "getting" -> Ring(engine.optInt("percent"), look.text, Modifier.size(24.dp), look.line)
        "failed" -> PlainButton("Try again") { speech.pick(id) }
        else -> {
            if (isUsed) Icon("check", color = look.text)
            else Text(engine.str("size"), style = Type.control, color = look.quiet)
            return
        }
    }
    Box(Modifier.offset(x = (Size.row - Size.iconAlone) / 2)) {
        IconButton("x", "Don't download ${engine.str("name")}", action = speech::dontGet)
    }
}
