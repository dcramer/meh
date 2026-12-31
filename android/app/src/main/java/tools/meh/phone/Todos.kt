package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
internal fun TodoRow(gateway: Gateway, row: JSONObject, isFirst: Boolean, isLast: Boolean) {
    val look = LocalLook.current
    val words = row.str("words")
    val notNow = "Not now" to { gateway.ask("put_off", "key" to row.str("key")) }
    val signIn = row.str("sign_in")
    val actions = row.rows("actions")
    val proof = row.rows("proof")
    var confirmRemove by remember { mutableStateOf<JSONObject?>(null) }
    confirmRemove?.let { pending ->
        AlertDialog(
            onDismissRequest = { confirmRemove = null },
            title = { Text("Remove this device?") },
            text = { Text("It will disconnect immediately. You can add it again later.") },
            confirmButton = {
                TextButton(onClick = {
                    gateway.deviceAction(pending)
                    confirmRemove = null
                }) { Text("Remove", color = look.failed) }
            },
            dismissButton = {
                TextButton(onClick = { confirmRemove = null }) { Text("Cancel") }
            }
        )
    }
    val (top, bottom) = (if (isFirst) Rounded.card else 0.dp) to (if (isLast && proof.isEmpty()) Rounded.card else 0.dp)
    SwipeRow(
        if (row.bool("can_wait")) listOf(notNow) else emptyList(), 52.dp,
        ground = look.raise, shape = RoundedCornerShape(top, top, bottom, bottom),
        inside = PaddingValues(
            start = 12.dp,
            top = 4.dp,
            end = if (signIn.isEmpty() && actions.isEmpty()) 12.dp else 4.dp,
            bottom = 4.dp
        )
    ) {
        Icon(row.str("icon"), color = if (row.bool("is_warning")) look.failed else look.quiet)
        Text(
            words, Modifier.weight(1f), style = Type.control, color = look.text,
            maxLines = 2, overflow = TextOverflow.Ellipsis
        )
        if (row.bool("in_browser")) {
            CircularProgressIndicator(Modifier.size(Size.icon), look.quiet, 2.dp, trackColor = Color.Transparent)
            PlainButton("Cancel") { gateway.ask("stop_sign_in") }
        } else if (signIn.isNotEmpty()) {
            PlainButton("Sign in", "Sign in, $words") { gateway.signIn(signIn) }
        } else if (actions.isNotEmpty()) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (action in actions) {
                    val label = action.str("label")
                    PlainButton(label, "$label, $words") {
                        if (action.bool("danger")) confirmRemove = action
                        else gateway.deviceAction(action)
                    }
                }
            }
        } else if (row.bool("open_devices")) {
            Text("In Devices", style = Type.note, color = look.quiet)
        } else {
            Text("On desktop", style = Type.note, color = look.quiet)
        }
    }
    if (proof.isNotEmpty()) ProofRows(
        proof, hasMore = false, Modifier.padding(top = 2.dp),
        RoundedCornerShape(bottomStart = if (isLast) Rounded.card else 0.dp, bottomEnd = if (isLast) Rounded.card else 0.dp)
    )
}
