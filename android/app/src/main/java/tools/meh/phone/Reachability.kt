package tools.meh.phone

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.text.format.DateUtils
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

private const val UPDATE_URL = "https://meh.tools/docs/mobile/"

internal fun openAppUpdate(context: Context) {
    runCatching {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(UPDATE_URL)))
    }
}

internal fun Gateway.cutOff(device: String) = when (standing) {
    "offline" -> "Can't reach ${name.ifEmpty { "your gateway" }}"
    "suspended" -> "This $device is suspended"
    "too_old" -> "meh is too old"
    else -> null
}

@Composable
internal fun ReachabilitySheet(gateway: Gateway, dismiss: () -> Unit) {
    val look = LocalLook.current
    val context = LocalContext.current
    val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
    val isNoInternet = gateway.standing == "offline" && !gateway.isNetworkSatisfied
    val headline = when {
        isNoInternet -> "No internet connection"
        else -> gateway.cutOff(device) ?: "Gateway offline"
    }
    val detail = when {
        isNoInternet -> "meh will reconnect automatically once this $device is back online."
        gateway.hasReachabilityIssue -> gateway.why
        else -> ""
    }
    LaunchedEffect(gateway) {
        snapshotFlow { gateway.standing }.drop(1).first { it == "online" }
        dismiss()
    }
    Sheet(dismiss, large = true) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).heightIn(min = 266.dp)
                .padding(horizontal = 16.dp).padding(bottom = 16.dp),
            verticalArrangement = Arrangement.SpaceBetween
        ) {
            Column(Modifier.padding(bottom = 14.dp)) {
                Row(
                    Modifier.padding(bottom = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    StateMark("failed")
                    Text(headline, style = Type.barTitle, color = look.text)
                }
                if (detail.isNotEmpty()) Text(detail, Modifier.padding(bottom = 14.dp), style = Type.control, color = look.quiet)
                val line = Modifier.fillMaxWidth().height(1.dp).background(look.line.copy(alpha = 0.6f))
                Spacer(line)
                Column(Modifier.padding(vertical = 6.dp)) {
                    DetailRow("This $device", gateway.networkLabel)
                    gateway.gatewayAddress?.let { DetailRow("Address", it, mono = true) }
                    gateway.lastHeardMs?.let {
                        val ago = DateUtils.getRelativeTimeSpanString(it, System.currentTimeMillis(), DateUtils.SECOND_IN_MILLIS)
                        DetailRow("Last heard", ago.toString())
                    }
                    val waiting = gateway.outboxWaiting
                    if (waiting > 0) DetailRow("Waiting", if (waiting == 1) "1 message" else "$waiting messages")
                }
                Spacer(line)
            }
            if (gateway.standing != "too_old") {
                RetryButton { gateway.lookAgain() }
            } else {
                Box(
                    Modifier.fillMaxWidth().height(Size.row).background(look.text, RoundedCornerShape(Rounded.card))
                        .press { openAppUpdate(context) },
                    contentAlignment = Alignment.Center
                ) {
                    Text("Update", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink)
                }
            }
        }
    }
}

@Composable
private fun DetailRow(name: String, value: String, mono: Boolean = false) {
    val look = LocalLook.current
    Row(Modifier.fillMaxWidth().padding(vertical = 5.dp), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(name, Modifier.alignByBaseline(), style = Type.note, color = look.quiet)
        Text(
            value, Modifier.padding(start = 12.dp).alignByBaseline(), style = if (mono) Type.mono(Size.note) else Type.note,
            color = look.text, maxLines = 1, overflow = TextOverflow.MiddleEllipsis
        )
    }
}

@Composable
private fun RetryButton(retry: () -> Unit) {
    val look = LocalLook.current
    val scope = rememberCoroutineScope()
    var retrying by remember { mutableStateOf(false) }
    Box(
        Modifier.fillMaxWidth().height(Size.row).background(look.text, RoundedCornerShape(Rounded.card))
            .press(!retrying) {
                retrying = true
                retry()
                scope.launch {
                    delay(1200)
                    retrying = false
                }
            },
        contentAlignment = Alignment.Center
    ) {
        if (retrying) {
            CircularProgressIndicator(Modifier.size(Size.icon), look.ink, 2.dp, trackColor = Color.Transparent)
        } else {
            Text("Try again", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink)
        }
    }
}
