package tools.meh.phone

import androidx.compose.material3.Text
import androidx.compose.runtime.*
import org.json.JSONObject

@Composable
internal fun AboutScreen(gateway: Gateway, back: () -> Unit, openCredits: () -> Unit) {
    val about = remember { Native.credits(JSONObject().put("for", "about")) }
    SettingsPage("About meh", back) {
        SettingsGroup {
            Fact("Version", "${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            Fact("Gateway", gateway.name.ifEmpty { "Not paired" })
            Fact("License", about.str("license"))
        }
        SettingsGroup {
            HubRow("globe", "Changelog", "GitHub") {
                gateway.ask("open_link", "url" to about.str("changelog"))
            }
            HubRow("file", "Credits", open = openCredits)
        }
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
