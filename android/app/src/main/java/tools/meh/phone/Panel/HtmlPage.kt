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
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

const val HTML = "html"
private val keepsHostFor = 60.seconds

class HtmlPageController(private val gateway: Gateway) {
    var openStep by mutableStateOf<JSONObject?>(null)
    var openThread by mutableStateOf<String?>(null)
    var confirmation by mutableStateOf<JSONObject?>(null)
        private set
    var hasCrashed by mutableStateOf(false)
        private set
    private var page: WebPage? = null
    private var closing: Job? = null

    fun handle(event: JSONObject) {
        when (event.str("heard")) {
            "open_html_step" -> openStep = event
            "open_thread_from_html" -> openThread = event.str("thread")
            "reload_page" -> if (event.str("of") == HTML) hasCrashed = false
            "confirm_html_action" -> confirmation = event.takeUnless { it.isNull("question") }
        }
    }

    fun answer(asked: JSONObject, yes: Boolean) {
        confirmation = null
        gateway.ask("answer_html_confirmation", "number" to asked.getLong("number"), "yes" to yes)
    }

    fun attach(container: ViewGroup): WebPage {
        closing?.cancel()
        val its = page?.takeIf { it.context === container.context }
            ?: WebPage(container.context, gateway, HTML, "Page", {}, ::crashed).also { page?.release(); page = it }
        (its.parent as? ViewGroup)?.removeView(its)
        return its
    }

    private fun crashed() {
        val its = page ?: return
        page = null
        hasCrashed = true
        closing?.cancel()
        if (its.parent == null) gateway.scope.launch { its.release() }
    }

    fun detach(container: ViewGroup, its: WebPage) {
        if (its.parent !== container) return
        container.removeView(its)
        if (its !== page) return its.release()
        its.isSeen(false)
        closing = gateway.scope.launch {
            delay(keepsHostFor)
            its.release()
            page = null
        }
    }
}

@SuppressLint("ViewConstructor")
private class HtmlPageContainer(context: Context, val html: HtmlPageController) : FrameLayout(context) {
    val page = html.attach(this).also { addView(it) }

    fun detach() = html.detach(this, page)
}

@Composable
fun HtmlPage(gateway: Gateway, isSeen: Boolean) {
    val look = LocalLook.current
    val state by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val isInFront = state.isAtLeast(Lifecycle.State.STARTED)
    key(gateway.pageReloads[HTML]) {
        if (!gateway.html.hasCrashed) AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { HtmlPageContainer(it, gateway.html) },
            update = {
                it.page.setBackgroundColor(look.ink.toArgb())
                it.page.isSeen(isSeen && isInFront)
            },
            onRelease = { it.detach() }
        )
    }
}

@Composable
fun ConfirmsHtmlAction(gateway: Gateway) {
    val asked = gateway.html.confirmation ?: return
    val answer = { yes: Boolean -> gateway.html.answer(asked, yes) }
    ConfirmAction(asked.str("question"), asked.str("button"), { answer(false) }, { answer(true) }) {}
}
