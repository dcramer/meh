package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
fun BlockedScreen(gateway: Gateway) {
    val look = LocalLook.current
    val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
    if (gateway.pairingFromBlocked) {
        val back = {
            gateway.pairingFromBlocked = false
            gateway.ask("cancel_pair")
        }
        BackHandler(onBack = back)
        Box(Modifier.fillMaxSize().background(look.ink).safeDrawingPadding()) {
            PairScreen(gateway, onBack = back)
        }
        return
    }
    Box(
        Modifier.fillMaxSize().background(look.ink).safeDrawingPadding(),
        contentAlignment = Alignment.Center
    ) {
        Column(
            Modifier.widthIn(max = 440.dp).fillMaxSize().padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally
        ) {
            Spacer(Modifier.weight(1f))
            Icon("meh-face-asleep", 44.dp, look.text)
            Spacer(Modifier.height(22.dp))
            Text(
                "This $device is blocked",
                Modifier.semantics { heading() },
                style = Type.sans(22.sp, FontWeight.SemiBold),
                color = look.text,
                textAlign = TextAlign.Center
            )
            Spacer(Modifier.height(22.dp))
            Column(
                Modifier.fillMaxWidth()
                    .background(look.raise, RoundedCornerShape(14.dp))
                    .padding(horizontal = 16.dp, vertical = 6.dp)
            ) {
                BlockedStep("1", AnnotatedString("Open meh on your computer"))
                BlockedStep(
                    "2",
                    buildAnnotatedString {
                        append("Go to ")
                        withStyle(SpanStyle(color = look.text, fontWeight = FontWeight.SemiBold)) {
                            append("Settings")
                        }
                        append(", then ")
                        withStyle(SpanStyle(color = look.text, fontWeight = FontWeight.SemiBold)) {
                            append("Devices")
                        }
                    }
                )
                BlockedStep(
                    "3",
                    buildAnnotatedString {
                        append("Choose this $device, then ")
                        withStyle(SpanStyle(color = look.text, fontWeight = FontWeight.SemiBold)) {
                            append("Unblock")
                        }
                    }
                )
            }
            Spacer(Modifier.weight(1f))
            Box(
                Modifier.heightIn(min = Size.row)
                    .press { gateway.pairingFromBlocked = true }
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    "Pair with another gateway",
                    style = Type.sans(15.sp, FontWeight.Medium),
                    color = look.quiet
                )
            }
            Spacer(Modifier.height(16.dp))
        }
    }
}

@Composable
private fun BlockedStep(number: String, words: AnnotatedString) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().padding(vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.Top
    ) {
        Text(
            number,
            Modifier.width(12.dp),
            style = Type.sans(16.sp, FontWeight.SemiBold),
            color = look.quiet
        )
        Text(
            words,
            Modifier.weight(1f),
            style = Type.sans(16.sp, FontWeight.Normal),
            color = look.thread,
            lineHeight = 22.sp
        )
    }
}
