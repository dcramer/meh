package tools.meh.phone

import android.annotation.SuppressLint
import android.content.Context
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

const val HTML = "html"
private val staysUnseenFor = 60.seconds

class InHtml(private val gateway: Gateway) {
    var opens by mutableStateOf<JSONObject?>(null)
    var goes by mutableStateOf<String?>(null)
    var asks by mutableStateOf<JSONObject?>(null)
        private set
    private var page: WebPage? = null
    private var leaving: Job? = null

    fun hears(event: JSONObject) {
        when (event.str("heard")) {
            "opens_in_html" -> opens = event
            "goes_from_html" -> goes = event.str("thread")
            "html_asks" -> asks = event.takeUnless { it.isNull("words") }
        }
    }

    fun answers(asked: JSONObject, yes: Boolean) {
        asks = null
        gateway.ask("confirm_in_html", "number" to asked.getLong("number"), "yes" to yes)
    }

    fun goesTo(holder: ViewGroup): WebPage {
        leaving?.cancel()
        val its = page?.takeIf { it.context === holder.context }
            ?: WebPage(holder.context, gateway, HTML, "Page", {}) {}.also { page?.release(); page = it }
        (its.parent as? ViewGroup)?.removeView(its)
        return its
    }

    fun leaves(holder: ViewGroup) {
        val its = page?.takeIf { it.parent === holder } ?: return
        holder.removeView(its)
        its.isSeen(false)
        leaving = gateway.scope.launch {
            delay(staysUnseenFor)
            its.release()
            page = null
        }
    }
}

@SuppressLint("ViewConstructor")
private class HoldsHtml(context: Context, val html: InHtml) : FrameLayout(context) {
    val page = html.goesTo(this).also { addView(it) }

    fun leaves() = html.leaves(this)
}

@Composable
fun HtmlPage(gateway: Gateway, isSeen: Boolean) {
    val look = LocalLook.current
    AndroidView(
        modifier = Modifier.fillMaxSize(),
        factory = { HoldsHtml(it, gateway.html) },
        update = {
            it.page.setBackgroundColor(look.ink.toArgb())
            it.page.isSeen(isSeen)
        },
        onRelease = { it.leaves() }
    )
}

@Composable
fun AsksInHtml(gateway: Gateway) {
    val asked = gateway.html.asks ?: return
    val answers = { yes: Boolean -> gateway.html.answers(asked, yes) }
    ConfirmAction(asked.str("words"), asked.str("button"), { answers(false) }, { answers(true) }) {}
}
