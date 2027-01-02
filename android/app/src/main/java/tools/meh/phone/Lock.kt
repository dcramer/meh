package tools.meh.phone

import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.view.Window
import android.view.WindowManager.LayoutParams.FLAG_SECURE
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.json.JSONObject

class PhoneLock(private val gateway: Gateway) {
    private val keyguard = gateway.context.getSystemService(KeyguardManager::class.java)
    private var secure by mutableStateOf(keyguard.isDeviceSecure)
    var known by mutableStateOf(false)
        private set
    var trouble by mutableStateOf<String?>(null)
    private var locked by mutableStateOf(false)
    private var unasked by mutableStateOf(false)
    private var away by mutableStateOf(true)
    private var returning: Job? = null
    private enum class Check(val title: String) {
        Open("Open meh"), Enable("Lock meh"), Disable("Stop locking meh")
    }
    private var check by mutableStateOf<Check?>(null)
    private var prompt: BiometricPrompt? = null
    private var window: Window? = null
    private var automatic = true
    private var previewed by mutableStateOf(false)
    var on by mutableStateOf(false)
        private set
    val checking get() = check != null
    val canChange get() = secure || on || gateway.mockShot
    val offered get() = canChange && (unasked || gateway.mockShot && gateway.shot == "lock" && !previewed)
    val covered get() = !known || on && (away || locked)
    val active get() = !away && !covered && !offered

    init {
        gateway.context.registerReceiver(object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                if (intent.action == Intent.ACTION_SCREEN_OFF) gateway.ask("lock")
            }
        }, IntentFilter(Intent.ACTION_SCREEN_OFF))
    }

    fun protect() {
        val preview = gateway.mockShot && (gateway.shot == "locked" || gateway.isShutOut)
        if ((!known || on || gateway.isShutOut) && !preview) window?.addFlags(FLAG_SECURE) else window?.clearFlags(FLAG_SECURE)
    }

    fun failed() {
        known = true
        protect()
    }

    fun bind(activity: FragmentActivity) {
        window = activity.window
        protect()
        prompt = BiometricPrompt(activity, object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                when (check) {
                    Check.Open -> gateway.ask("unlock")
                    Check.Enable -> keep(true)
                    Check.Disable -> keep(false)
                    null -> Unit
                }
                check = null
            }

            override fun onAuthenticationError(code: Int, message: CharSequence) {
                check = null
                gateway.notifications.cancelAnswer()
                if (code != BiometricPrompt.ERROR_USER_CANCELED && code != BiometricPrompt.ERROR_CANCELED &&
                    code != BiometricPrompt.ERROR_NEGATIVE_BUTTON) trouble = message.toString()
            }
        })
    }

    fun unbind() {
        window = null
        prompt = null
    }

    fun hear(event: JSONObject) {
        known = true
        on = event.bool("is_on")
        protect()
        unasked = event.bool("is_unasked")
        locked = event.bool("is_locked")
        if (locked && !away && automatic && !gateway.mockShot && !keyguard.isKeyguardLocked) open()
    }

    fun front() {
        if (gateway.phone == 0L) return
        returning?.cancel()
        returning = gateway.scope.launch(start = CoroutineStart.UNDISPATCHED) {
            gateway.request(json("ask" to "in_front"))
            secure = keyguard.isDeviceSecure
            away = false
            if (locked && automatic && !gateway.mockShot) open()
        }
    }

    fun pause() {
        returning?.cancel()
    }

    fun back() {
        away = true
        if (!checking) gateway.notifications.cancelAnswer()
        automatic = !checking
    }

    fun showLocked() {
        if (!gateway.mockShot || previewed) return
        previewed = true
        gateway.ask("choose_lock", "on" to true)
        gateway.ask("lock")
    }

    fun open() {
        if (!locked || checking || away) return
        automatic = false
        if (keyguard.isDeviceSecure) authenticate(Check.Open) else gateway.ask("unlock")
    }

    fun choose(enabled: Boolean) = authenticate(if (enabled) Check.Enable else Check.Disable)

    fun decline() {
        previewed = true
        trouble = null
        keep(false)
    }

    private fun keep(enabled: Boolean) {
        trouble = null
        gateway.scope.launch {
            try {
                gateway.request(json("ask" to "choose_lock", "on" to enabled))
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                trouble = error.message ?: "Couldn't save setting."
            }
        }
    }

    private fun authenticate(why: Check) {
        val owner = prompt ?: return
        if (checking) return
        trouble = null
        check = why
        owner.authenticate(BiometricPrompt.PromptInfo.Builder()
            .setTitle(why.title)
            .setAllowedAuthenticators(BIOMETRIC_WEAK or DEVICE_CREDENTIAL)
            .build())
    }
}

@Composable
fun LockRow(gateway: Gateway) {
    val lock = gateway.lock
    Box(Modifier.semantics { stateDescription = if (lock.on) "On" else "Off" }.press { lock.choose(!lock.on) }) {
        Panel {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(Modifier.width(24.dp), Alignment.Center) { Icon("lock") }
                Text("Use screen lock", Modifier.weight(1f),
                    style = Type.sans(Size.control, FontWeight.SemiBold), color = LocalLook.current.text)
                Switch(lock.on)
            }
        }
    }
}

@Composable
private fun LockButton(words: String, lock: PhoneLock, action: () -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.fillMaxWidth().heightIn(min = Size.row).background(look.main, RoundedCornerShape(Rounded.control))
            .press(!lock.checking, action = action),
        contentAlignment = Alignment.Center
    ) {
        Text(words, style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink)
    }
}

@Composable
fun LockOffer(gateway: Gateway) {
    val look = LocalLook.current
    val device = deviceKind()
    Column(
        Modifier.widthIn(max = 440.dp).fillMaxSize().safeDrawingPadding()
            .padding(start = 24.dp, end = 24.dp, bottom = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Spacer(Modifier.weight(1f))
        Icon("lock", 36.dp, look.text, Modifier.padding(bottom = 12.dp))
        Text("Use your screen lock for meh", Modifier.semantics { heading() }, style = Type.pageTitle, color = look.text)
        Text("meh can run things on your devices. This keeps out anyone else who's holding your $device.",
            style = Type.reading, color = look.quiet, lineHeight = 24.sp)
        gateway.lock.trouble?.let { FailedLine(it) }
        Spacer(Modifier.weight(1f))
        LockButton("Use screen lock", gateway.lock) { gateway.lock.choose(true) }
        Box(Modifier.align(Alignment.CenterHorizontally)) { QuietButton("Not now", gateway.lock::decline) }
    }
}

@Composable
fun LockCover(lock: PhoneLock) {
    val look = LocalLook.current
    Column(
        Modifier.widthIn(max = 440.dp).fillMaxSize().safeDrawingPadding().padding(horizontal = 24.dp)
            .padding(bottom = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        Spacer(Modifier.weight(1f))
        Icon(Icons.meh, 72.dp, look.text)
        Spacer(Modifier.weight(1f))
        LockButton("Unlock", lock, lock::open)
    }
}
