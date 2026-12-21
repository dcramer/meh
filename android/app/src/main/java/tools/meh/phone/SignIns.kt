package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
internal fun SignInRow(gateway: Gateway, row: JSONObject) {
    val look = LocalLook.current
    val to = row.str("to")
    val notNow = "Not now" to { gateway.ask("put_off_sign_in", "to" to to) }
    SwipeRow(listOf(notNow), 56.dp) {
        Icon(row.str("icon"), color = look.text)
        Text(
            row.str("name"), Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.SemiBold),
            color = look.text, maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        if (row.bool("in_browser")) {
            CircularProgressIndicator(Modifier.size(Size.icon), look.quiet, 2.dp, trackColor = Color.Transparent)
        }
        PlainButton("Sign in", row.str("says")) { gateway.signIn(to) }
    }
}

@Composable
internal fun SignInsSheet(gateway: Gateway) {
    Sheet({ gateway.showsSignIns = false }, large = true) {
        LazyColumn(contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 16.dp)) {
            items(gateway.signIns, key = { it.str("to") }) { row -> SignInRow(gateway, row) }
        }
    }
}
