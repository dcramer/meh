package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import org.json.JSONObject

@Composable
internal fun UsageScreen(gateway: Gateway, back: () -> Unit, open: (String) -> Unit) {
    DisposableEffect(gateway) {
        gateway.ask("usage", "on" to true)
        onDispose { gateway.ask("usage", "on" to false) }
    }
    SettingsPage("Usage", back, spacing = 28.dp) {
        val usage = gateway.usage ?: return@SettingsPage
        val profiles = usage.rows("profiles")
        if (profiles.isEmpty()) {
            NoProfiles(gateway, "There are no profiles yet.", open)
        } else {
            RowGroup("Profiles") {
                for (profile in profiles) {
                    Box(Modifier.press { open(profile.str("id")) }) {
                        Panel { ProfileCard(profile) }
                    }
                }
            }
            RowGroup(usage.str("period")) {
                Panel { Total(usage) }
            }
        }
    }
}

@Composable
private fun ProfileCard(profile: JSONObject) {
    val look = LocalLook.current
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(profile.str("icon"), 24.dp, look.code)
            Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(profile.str("name"), style = Type.heading, color = look.text)
                Text(profile.str("account"), style = Type.control, color = look.quiet,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        val windows = profile.rows("windows")
        if (windows.isNotEmpty()) {
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val count = ((maxWidth + 20.dp) / 150.dp).toInt().coerceAtLeast(1)
                val width = (maxWidth - 20.dp * (count - 1)) / count
                Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    for (row in windows.chunked(count)) {
                        Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                            for (window in row) Meter(window, Modifier.width(width))
                        }
                    }
                }
            }
        }
        for (field in listOf("note", "used")) {
            if (!profile.isNull(field)) Text(profile.str(field), style = Type.control, color = look.quiet)
        }
    }
}

@Composable
private fun Meter(window: JSONObject, modifier: Modifier) {
    val look = LocalLook.current
    val left = window.optDouble("left").takeIf { it.isFinite() }?.toFloat()
    val label = left?.let { "${it.roundToInt()}% left" }
    val name = window.str("name")
    val resets = window.str("resets")
    Column(
        modifier.clearAndSetSemantics {
            contentDescription = listOfNotNull(name, label, resets.ifBlank { null }).joinToString(", ")
        },
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(name, Modifier.weight(1f), style = Type.control, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (label != null) Text(label, style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
        }
        if (left != null) {
            val share by animateFloatAsState(
                (left / 100f).coerceIn(0f, 1f),
                tween(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
            )
            Box(Modifier.fillMaxWidth().height(6.dp).background(look.raise3, CircleShape)) {
                val tint = if (window.bool("low")) look.text else look.quiet
                Spacer(Modifier.fillMaxWidth(share).fillMaxHeight().background(tint, CircleShape))
            }
        }
        if (resets.isNotEmpty()) Text(resets, style = Type.note, color = look.quiet)
    }
}

@Composable
private fun Total(usage: JSONObject) {
    val look = LocalLook.current
    val words = when {
        usage.isNull("total") -> if (usage.bool("asking")) "Asking your gateway"
            else usage.str("problem").ifEmpty { "Your gateway keeps these numbers." }
        usage.isNull("without") -> usage.str("total")
        else -> "${usage.str("total")}, without ${usage.str("without")}"
    }
    val days = usage.rows("days")
    val most = days.maxOfOrNull { it.optDouble("tokens") } ?: 0.0
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Text(words, style = Type.control, color = look.text)
        if (most > 0) {
            val peak = days.indexOfFirst { it.optDouble("tokens") == most }
            Column(
                Modifier.clearAndSetSemantics {
                    contentDescription = "Tokens per day: " + days.joinToString(", ") { "${it.str("said")} on ${it.str("name")}" }
                },
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.Bottom
                ) {
                    for ((index, day) in days.withIndex()) {
                        val height = (56 * day.optDouble("tokens") / most).coerceAtLeast(2.0).dp
                        Column(
                            Modifier.weight(1f),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            if (index == peak) {
                                Text(day.str("said"), Modifier.wrapContentWidth(unbounded = true), style = Type.note, color = look.quiet)
                            }
                            Spacer(Modifier.fillMaxWidth().height(height)
                                .background(look.bar, RoundedCornerShape(topStart = 3.dp, topEnd = 3.dp)))
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(days.first().str("name"), style = Type.note, color = look.quiet)
                    Text(days.last().str("name"), style = Type.note, color = look.quiet)
                }
            }
        }
    }
}
