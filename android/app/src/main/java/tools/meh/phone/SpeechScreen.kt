package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

@Composable
fun SpeechScreen(gateway: Gateway, back: () -> Unit) {
    val look = LocalLook.current
    val speech = gateway.speech
    val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
    val detail = when (speech.state) {
        "waits" -> "Waits for Wi-Fi."
        "getting" -> "Downloading, ${speech.percent}%"
        "here" -> "Talk instead of typing. ${speech.size}."
        else -> "Runs on this $device. ${speech.size}."
    }
    SettingsPage("Speech to text", back) {
        SettingsGroup {
            Panel {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                        Text("Speech to text", style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                        if (speech.state == "failed") FailedLine(speech.why)
                        else Text(detail, style = Type.control, color = look.quiet)
                    }
                    when (speech.state) {
                        "waits" -> {
                            PlainButton("Cancel") { speech.remove() }
                            PlainButton("Download now") { speech.download(true) }
                        }
                        "getting" -> PlainButton("Cancel") { speech.remove() }
                        "here" -> PlainButton("Remove") { speech.remove() }
                        "failed" -> {
                            PlainButton("Cancel") { speech.remove() }
                            PlainButton("Try again") { speech.download() }
                        }
                        else -> PlainButton("Download") { speech.download() }
                    }
                }
            }
        }
    }
}
