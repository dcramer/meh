package tools.meh.phone

import android.annotation.SuppressLint
import android.content.Context
import android.util.Base64
import android.view.ActionMode
import android.view.Menu
import android.view.MenuItem
import android.view.MotionEvent
import android.webkit.*
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.File
import java.io.InputStream
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject

private const val address = "meh://page/"
private const val lockdown = """
    delete window.RTCPeerConnection;
    delete window.webkitRTCPeerConnection;
    delete window.WebTransport;
    if (window !== window.top) {
        delete window.ipc;
        delete Navigator.prototype.clipboard;
        delete Navigator.prototype.share;
        delete Document.prototype.execCommand;
    }
"""

fun keepsBehind(fence: Int, context: Context, then: () -> Unit) {
    val port = fence.takeIf { it > 0 } ?: 9
    val config = ProxyConfig.Builder().addProxyRule("http://127.0.0.1:$port").removeImplicitRules().build()
    ProxyController.getInstance().setProxyOverride(config, context.mainExecutor, then)
}

@Composable
fun PageView(gateway: Gateway, of: String = "", name: String = "Conversation") {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    DisposableEffect(of) { onDispose { gateway.pageReloads.remove(of) } }
    val supported = remember {
        WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)
    }
    if (!supported) {
        Box(Modifier.fillMaxSize().padding(24.dp), Alignment.Center) {
            FailedLine("Update Android System WebView to open this conversation.")
        }
        return
    }
    key(gateway.pageReloads[of]) {
        var crashed by remember { mutableStateOf(false) }
        if (!crashed) AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { context -> WebPage(context, gateway, of, name, { focus.clearFocus() }) { crashed = true } },
            update = { it.setBackgroundColor(look.ink.toArgb()) },
            onRelease = { it.release() }
        )
    }
}

@SuppressLint("SetJavaScriptEnabled", "ViewConstructor")
class WebPage(
    context: Context,
    val gateway: Gateway,
    val of: String,
    name: String,
    val touched: () -> Unit,
    crashed: () -> Unit
) : WebView(context) {
    private val run: (String) -> Unit = { js ->
        evaluateJavascript(js) { if ((of == HTML || of == ARTIFACT) && "\"post\"" in js) hasDrawn() }
    }
    private var released = false
    private var isSeen = true

    init {
        contentDescription = name
        importantForAutofill = IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        layoutParams = android.view.ViewGroup.LayoutParams(
            android.view.ViewGroup.LayoutParams.MATCH_PARENT,
            android.view.ViewGroup.LayoutParams.MATCH_PARENT
        )
        settings.apply {
            javaScriptEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            setSupportZoom(false)
            setGeolocationEnabled(false)
            cacheMode = WebSettings.LOAD_NO_CACHE
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            mediaPlaybackRequiresUserGesture = false
        }
        CookieManager.getInstance().setAcceptCookie(false)
        webViewClient = PageClient(gateway, of) {
            isReady(false)
            crashed()
        }
        webChromeClient = object : WebChromeClient() {
            override fun onPermissionRequest(request: PermissionRequest) = request.deny()
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)
        ) {
            val origins = setOf("*")
            WebViewCompat.addWebMessageListener(this, "ipc", origins) { view, message, _, main, _ ->
                if (main && view.url == address && message.type == WebMessageCompat.TYPE_STRING) {
                    val said = message.data?.let { runCatching { JSONObject(it) }.getOrNull() }
                    if (said != null) {
                        if ("ready" in listOf(said.str("call"), said.str("type"))) isReady(true)
                        gateway.keepDrafts()
                        val artifactThread = if (of == ARTIFACT) {
                            gateway.artifact.state?.str("thread")?.takeIf { it.isNotEmpty() }
                        } else {
                            null
                        }
                        gateway.ask(
                            "page_said",
                            "said" to said,
                            "of" to of.ifEmpty { null },
                            "attaching_new" to gateway.isArriving("new"),
                            "attaching_thread" to (artifactThread != null && gateway.isArriving(artifactThread))
                        )
                    }
                }
            }
            WebViewCompat.addDocumentStartJavaScript(this, lockdown, origins)
            gateway.runPages[of] = run
            keepsBehind(gateway.fence, context) { if (!released) loadUrl(address) }
        }
    }

    private fun isReady(on: Boolean) {
        when (of) {
            "" -> gateway.loaded = on
            HTML, ARTIFACT -> gateway.panelReady = false
            else -> gateway.panelReady = on
        }
    }

    private fun hasDrawn() = postVisualStateCallback(0, object : VisualStateCallback() {
        override fun onComplete(request: Long) {
            gateway.panelReady = true
        }
    })

    fun isSeen(now: Boolean) {
        if (isSeen == now) return
        isSeen = now
        importantForAccessibility = if (now) IMPORTANT_FOR_ACCESSIBILITY_AUTO else IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        if (now) onResume() else onPause()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            touched()
            if (of == HTML || of == ARTIFACT) parent?.requestDisallowInterceptTouchEvent(true)
        }
        return super.onTouchEvent(event)
    }

    override fun startActionMode(callback: ActionMode.Callback, type: Int): ActionMode? {
        if (of == HTML || of == ARTIFACT) return super.startActionMode(callback, type)
        val isConversation = of.isEmpty()
        val selection = object : ActionMode.Callback2() {
            private var reply: MenuItem? = null
            private var copy: MenuItem? = null

            override fun onCreateActionMode(mode: ActionMode, menu: Menu): Boolean {
                if (!callback.onCreateActionMode(mode, menu)) return false
                reply = menu.add("Reply")
                if (isConversation) copy = menu.add("Copy message")
                return true
            }

            override fun onPrepareActionMode(mode: ActionMode, menu: Menu) = callback.onPrepareActionMode(mode, menu)

            override fun onActionItemClicked(mode: ActionMode, item: MenuItem): Boolean {
                if (item === reply) {
                    if (isConversation) gateway.ask("reply_to_message")
                    else gateway.ask("reply_to_message", "of" to of)
                    mode.finish()
                    return true
                }
                if (copy == null || item !== copy) return callback.onActionItemClicked(mode, item)
                gateway.ask("copy_message")
                mode.finish()
                return true
            }

            override fun onDestroyActionMode(mode: ActionMode) = callback.onDestroyActionMode(mode)

            override fun onGetContentRect(mode: ActionMode, view: android.view.View, out: android.graphics.Rect) {
                if (callback is ActionMode.Callback2) callback.onGetContentRect(mode, view, out)
                else super.onGetContentRect(mode, view, out)
            }
        }
        return super.startActionMode(selection, type)
    }

    fun release() {
        released = true
        if (gateway.runPages[of] === run) {
            gateway.runPages.remove(of)
            isReady(false)
        }
        destroy()
    }
}

private class PageClient(val gateway: Gateway, val of: String, val crashed: () -> Unit) : WebViewClient() {
    override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        crashed()
        gateway.ask("page_crashed", "of" to of.ifEmpty { null })
        return true
    }

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        val url = request.url
        if (of == ARTIFACT) {
            val isArtifactBundle = url.scheme == "https" && url.host == "meh-artifact.invalid"
            return request.isForMainFrame || !isArtifactBundle
        }
        val isWritten = of != HTML && url.toString() == "about:srcdoc"
        val isOurs = url.scheme == "meh-app" && url.authority == "frame"
        return request.isForMainFrame || !(isWritten || isOurs)
    }

    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
        val url = request.url
        val path = url.path.orEmpty()
        if (request.isForMainFrame) {
            if (url.toString() != address || request.method != "GET") return missing()
            val asset = if (of == HTML || of == ARTIFACT) "frame.html" else "conversation.html"
            return response("text/html", gateway.context.assets.open(asset))
        }
        if (of == ARTIFACT) {
            if (url.scheme != "https" || url.host != "meh-artifact.invalid" || request.method != "GET") {
                return missing()
            }
            val dest = request.requestHeaders?.entries
                ?.firstOrNull { it.key.equals("sec-fetch-dest", ignoreCase = true) }
                ?.value
                ?.lowercase()
                .orEmpty()
            val accept = request.requestHeaders?.entries
                ?.firstOrNull { it.key.equals("accept", ignoreCase = true) }
                ?.value
                ?.lowercase()
                .orEmpty()
            val isDocNav = dest == "document" || dest == "iframe" || (dest.isEmpty() && "text/html" in accept)
            val ask = json("ask" to "frame", "path" to path, "of" to ARTIFACT, "is_doc_nav" to isDocNav)
            return runCatching {
                val found = runBlocking { withTimeout(30_000) { gateway.request(ask) as JSONObject } }
                if (!found.has("bytes")) return missing(found.optInt("status", 404))
                val bytes = Base64.decode(found.getString("bytes"), Base64.DEFAULT)
                val mime = found.str("mime").ifEmpty { "application/octet-stream" }
                val status = found.optInt("status", 200)
                response(
                    mime,
                    bytes.inputStream(),
                    found.getString("policy"),
                    status = status,
                    isArtifact = true
                )
            }.getOrElse { missing() }
        }
        if (of == HTML && url.scheme != "meh-app") return missing()
        if (url.scheme == "https") {
            val host = url.host ?: return missing()
            if (':' in host || host.all { it.isDigit() || it == '.' }) return missing()
            return null
        }
        if (request.method != "GET") return missing()
        val range = request.requestHeaders?.entries
            ?.firstOrNull { it.key.equals("range", ignoreCase = true) }
            ?.value
        val frame = url.scheme == "meh-app" && url.authority == "frame"
        val ask = when {
            frame -> json("ask" to "frame", "path" to path, "of" to of.ifEmpty { null })
            url.scheme == "meh" && url.authority == "page" && listOf("/preview/", "/light/", "/blob/", "/file/", "/video/", "/icon/").any(path::startsWith) ->
                json("ask" to "served", "path" to path, "of" to of.ifEmpty { null }, "range" to range)
            else -> return missing()
        }
        return runCatching {
            val found = runBlocking { withTimeout(30_000) { gateway.request(ask) as JSONObject } }
            if (frame) {
                if (!found.has("bytes")) return missing(found.optInt("status", 404))
                val bytes = Base64.decode(found.getString("bytes"), Base64.DEFAULT)
                return response("text/html", bytes.inputStream(), found.getString("policy"))
            }
            if (!found.has("picture")) return missing(found.optInt("status", 404))
            val file = File(found.getString("picture"))
            val status = found.optInt("status", 200)
            val contentRange = found.str("content_range").ifEmpty { null }
            val acceptRanges = found.optBoolean("accept_ranges", false)
            response(
                found.getString("mime"),
                file.inputStream(),
                "default-src 'none'; sandbox",
                status = status,
                contentRange = contentRange,
                acceptRanges = acceptRanges,
                contentLength = file.length()
            )
        }.getOrElse { missing() }
    }

    private fun missing(status: Int = 404): WebResourceResponse {
        val reason = "Not here"
        return WebResourceResponse("text/plain", "utf-8", status, reason, emptyMap(), reason.byteInputStream())
    }

    private fun response(
        mime: String,
        body: InputStream,
        policy: String? = null,
        status: Int = 200,
        contentRange: String? = null,
        acceptRanges: Boolean = false,
        contentLength: Long? = null,
        isArtifact: Boolean = false
    ): WebResourceResponse {
        val headers = mutableMapOf(
            "X-Content-Type-Options" to "nosniff",
            "Cache-Control" to "no-store",
            "Permissions-Policy" to "camera=(), microphone=(), geolocation=(), clipboard-read=(), clipboard-write=()"
        )
        if (policy != null) headers["Content-Security-Policy"] = policy
        if (isArtifact) {
            headers["Referrer-Policy"] = "no-referrer"
            headers["Access-Control-Allow-Origin"] = "*"
        }
        if (acceptRanges) headers["Accept-Ranges"] = "bytes"
        if (contentRange != null) headers["Content-Range"] = contentRange
        if (contentLength != null) headers["Content-Length"] = contentLength.toString()
        val reason = when (status) {
            206 -> "Partial Content"
            403 -> "Forbidden"
            404 -> "Not Found"
            else -> "OK"
        }
        val type = mime.substringBefore(';').trim()
        return WebResourceResponse(type, if (type.startsWith("text/")) "utf-8" else null, status, reason, headers, body)
    }
}
