package tools.meh.phone

import android.content.ActivityNotFoundException
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import org.json.JSONObject

@Composable
internal fun AboutScreen(gateway: Gateway, back: () -> Unit, openCredits: () -> Unit) {
    val context = LocalContext.current
    val about = remember { Native.credits(JSONObject().put("for", "about")) }
    var trouble by remember { mutableStateOf<String?>(null) }
    SettingsPage("About meh", back) {
        SettingsGroup {
            Fact("Version", "${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            Fact("Gateway", gateway.name.ifEmpty { "Not paired" })
            Fact("License", about.str("license"))
        }
        SettingsGroup {
            HubRow("globe", "Changelog", "GitHub") {
                trouble = try {
                    context.openLink(about.str("changelog"))
                    null
                } catch (_: ActivityNotFoundException) {
                    "Couldn't open that link."
                }
            }
            HubRow("file", "Credits", open = openCredits)
        }
        trouble?.let { FailedLine(it) }
        SettingsGroup {
            Panel {
                Text(
                    "The app keeps its device key, your gateway address, drafts, unsent messages, and cached copies of recent threads. Full conversations stay on your workers.",
                    style = Type.control, color = LocalLook.current.quiet
                )
            }
        }
    }
}
