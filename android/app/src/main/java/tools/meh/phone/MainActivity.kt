package tools.meh.phone

import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.util.Log
import android.view.Window
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.core.view.WindowCompat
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

class MainActivity : ComponentActivity() {
    private val gateway by lazy { (application as Meh).gateway(intent) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) intent.data?.let(gateway::link)
        setContent {
            val theme = Theme.from(gateway.look)
            val look = Look.of(theme, isSystemInDarkTheme())
            SideEffect {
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
                Box(Modifier.fillMaxSize().background(look.ink)) {
                    when (gateway.standing) {
                        "starting" -> Unit
                        "unpaired", "removed" -> {
                            Box(Modifier.safeDrawingPadding()) { PairScreen(gateway) }
                            ShotReady(gateway, gateway.shot == "pair")
                        }
                        else -> if (gateway.state.has("threads")) {
                            PageActions(gateway)
                            Shell(gateway)
                        }
                    }
                }
            }
        }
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
