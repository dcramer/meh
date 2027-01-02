package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
fun UsageSheet(gateway: Gateway, profile: String, openProfile: (String) -> Unit, dismiss: () -> Unit) {
    fun open(id: String) {
        dismiss()
        openProfile(id)
    }
    Sheet(dismiss, large = true) {
        FollowUsage(gateway, "sheet")
        val (its, others) = gateway.usage?.rows("profiles").orEmpty().partition { it.str("id") == profile }
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)
                .padding(bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            its.firstOrNull()?.let { ProfileUsage(it) { open(profile) } }
            if (others.isNotEmpty()) Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                OtherProfiles()
                for (other in others) {
                    ChoiceLine(json("icon" to other.str("icon")), other.str("name"), other.str("left"), 0.dp) {
                        open(other.str("id"))
                    }
                }
            }
        }
    }
}

@Composable
fun OtherProfiles(modifier: Modifier = Modifier) {
    Text("Other profiles", modifier.semantics { heading() }, style = Type.heading, color = LocalLook.current.text)
}

@Composable
fun ProfileUsage(profile: JSONObject, open: () -> Unit) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = Size.row).press(action = open),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            ProfileHead(profile, Modifier.weight(1f))
            Icon("chevron-right", 14.dp)
        }
        val windows = remember(profile) { profile.typed<List<LimitWindow>>("windows") }
        if (windows.isNotEmpty()) Meters(windows)
        if (!profile.isNull("note")) Text(profile.str("note"), style = Type.control, color = look.quiet)
    }
}
