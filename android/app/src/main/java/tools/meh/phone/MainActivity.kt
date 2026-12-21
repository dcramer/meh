package tools.meh.phone

import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.util.Log
import android.view.Window
import android.view.WindowManager.LayoutParams.FLAG_SECURE
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.core.view.WindowCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.delay

fun Window.bars(look: Look) {
    WindowCompat.getInsetsController(this, decorView).apply {
        isAppearanceLightStatusBars = !look.isDark
        isAppearanceLightNavigationBars = !look.isDark
    }
}

class Meh : Application() {
    private var connection: Gateway? = null

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        connection?.speech?.tight()
    }

    fun gateway(intent: Intent) = connection ?: Gateway(this, intent).also { connection = it }
}

class MainActivity : FragmentActivity() {
    private val gateway by lazy { (application as Meh).gateway(intent) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val lock = gateway.lock
        lock.bind(this)
        if (lock.protect) window.addFlags(FLAG_SECURE)
        if (savedInstanceState == null) intent.data?.let(gateway::link)
        setContent {
            val theme = gateway.theme
            val look = Look.of(theme, isSystemInDarkTheme())
            SideEffect {
                if (lock.protect) window.addFlags(FLAG_SECURE) else window.clearFlags(FLAG_SECURE)
                window.bars(look)
            }
            LaunchedEffect(look) {
                gateway.ask("theme", "theme" to theme.slug, "dark" to look.isDark)
            }
            CompositionLocalProvider(
                LocalLook provides look,
                LocalStill provides (gateway.shot != null),
                LocalTextSelectionColors provides TextSelectionColors(look.text, look.focus.copy(alpha = 0.3f))
            ) {
                val pages = rememberSaveableStateHolder()
                val online = gateway.standing == "online"
                LaunchedEffect(online) {
                    if (online && gateway.shot == "locked") lock.showLocked()
                }
                Box(Modifier.fillMaxSize().background(look.ink), contentAlignment = Alignment.TopCenter) {
                    when {
                        !lock.known -> Unit
                        lock.covered -> {
                            LockCover(lock)
                            ShotReady(gateway, online && gateway.shot == "locked" && lock.on)
                        }
                        gateway.standing == "starting" -> Unit
                        gateway.standing == "unpaired" || gateway.standing == "removed" -> {
                            Box(Modifier.safeDrawingPadding()) { PairScreen(gateway) }
                            ShotReady(gateway, gateway.shot == "pair")
                        }
                        lock.offered -> {
                            LockOffer(gateway)
                            ShotReady(gateway, online && gateway.shot == "lock")
                        }
                        gateway.state.has("threads") -> pages.SaveableStateProvider(gateway.you) {
                            if (lock.active) NotificationAccess(gateway)
                            PageActions(gateway)
                            Shell(gateway)
                        }
                    }
                }
            }
        }
    }

    override fun onDestroy() {
        gateway.lock.unbind()
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.data?.let(gateway::link)
    }

    override fun onStart() {
        super.onStart()
        gateway.front()
    }

    override fun onStop() {
        gateway.back()
        super.onStop()
    }
}

@Composable
fun ShotReady(gateway: Gateway, ready: Boolean) {
    if (gateway.shot != null && ready && (gateway.shotSay == null || gateway.shotAnswered)) {
        LaunchedEffect(gateway.shot) {
            delay(1100)
            withFrameNanos { Log.i("MehShot", "ready") }
        }
    }
}
