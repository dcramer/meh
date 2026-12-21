package tools.meh.phone

import android.Manifest
import android.animation.ValueAnimator
import android.content.pm.PackageManager
import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.*
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.dp

@Composable
fun TalkButton(gateway: Gateway, draft: String, focus: FocusRequester) {
    val speech = gateway.speech
    val talk = speech.talk?.takeIf { it.draft == draft }
    DisposableEffect(draft) {
        onDispose { speech.leave(draft) }
    }
    if (talk == null && speech.state != "here") {
        GetSpeechButton(speech)
        return
    }

    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) speech.listen(draft) else gateway.trouble = Speech.denied
    }

    fun press() {
        when {
            speech.talk != null -> speech.stop()
            gateway.context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED ->
                speech.listen(draft)
            else -> request.launch(Manifest.permission.RECORD_AUDIO)
        }
        focus.requestFocus()
    }

    val label = when {
        talk == null -> "Hold to talk"
        talk.isOver -> "Writing it down"
        else -> "Stop listening"
    }
    if (talk != null && !talk.isOver) {
        val view = LocalView.current
        DisposableEffect(view) {
            val previous = view.keepScreenOn
            view.keepScreenOn = true
            onDispose { view.keepScreenOn = previous }
        }
        IconButton("x", "Throw away", action = speech::throwAway)
    }
    Box(
        Modifier.size(Size.row).semantics {
            role = Role.Button
            contentDescription = label
            onClick {
                press()
                true
            }
        }.pointerInput(draft, focus) {
            detectTapGestures(onPress = {
                val down = SystemClock.elapsedRealtime()
                press()
                val started = speech.talk
                tryAwaitRelease()
                if (started != null && speech.talk == started && SystemClock.elapsedRealtime() - down >= 700) {
                    speech.stop()
                }
            })
        },
        contentAlignment = Alignment.Center
    ) {
        if (talk == null) {
            Icon("mic")
        } else {
            Box(Modifier.size(Size.round).background(LocalLook.current.raise3, CircleShape), Alignment.Center) {
                if (talk.isOver) Spinner() else Meter(speech.levels)
            }
        }
    }
}

@Composable
private fun Meter(levels: List<Float>) {
    Row(horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.CenterVertically) {
        for (level in levels) {
            val height by animateDpAsState(
                (3 + 11 * level).dp,
                tween(if (LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
            )
            Spacer(Modifier.width(2.dp).height(height).background(LocalLook.current.text, CircleShape))
        }
    }
}

@Composable
private fun Spinner() {
    if (LocalStill.current || !ValueAnimator.areAnimatorsEnabled()) {
        Icon("loader-circle", 13.dp)
    } else {
        val angle by rememberInfiniteTransition().animateFloat(
            0f, 360f, infiniteRepeatable(tween(1600, easing = LinearEasing))
        )
        Icon("loader-circle", 13.dp, modifier = Modifier.rotate(angle))
    }
}

@Composable
private fun GetSpeechButton(speech: Speech) {
    val look = LocalLook.current
    var expanded by remember { mutableStateOf(false) }
    val loading = speech.state == "getting"
    val waiting = speech.state == "waits"
    val progress = speech.percent
    Box {
        Box(
            Modifier.size(Size.row).press { expanded = true }.semantics {
                contentDescription = "Speech to text"
                if (loading) stateDescription = "Downloading, $progress%"
            },
            contentAlignment = Alignment.Center
        ) {
            if (loading) {
                val sweep by animateFloatAsState(
                    3.6f * progress,
                    tween(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
                )
                Canvas(Modifier.size(24.dp)) {
                    val ring = Stroke(2.dp.toPx(), cap = StrokeCap.Round)
                    drawCircle(look.line, style = ring)
                    drawArc(look.text, -90f, sweep, false, style = ring)
                }
            }
            Icon("mic", if (loading) 11.dp else 16.dp, if (waiting) look.faint else look.quiet)
        }
        ChoiceMenu(expanded, { expanded = false }) {
            val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
            val (title, about) = when (speech.state) {
                "waits" -> "Speech to text waits for Wi-Fi" to "It's ${speech.size}."
                "getting" -> "Downloading speech to text, $progress%" to "It goes on while meh is open."
                "failed" -> "Couldn't download speech to text" to speech.why
                else -> "Talk instead of typing" to
                    "meh downloads a model, ${speech.size}, and runs it on this $device. Your voice never leaves it."
            }
            Text(title, Modifier.padding(horizontal = 16.dp, vertical = 6.dp).semantics { heading() },
                color = look.text, style = Type.control)
            MenuTitle(about)
            val choices = when {
                waiting -> listOf("Download now" to { speech.download(true) }, "Don't download" to speech::remove)
                loading -> listOf("Stop downloading" to speech::remove)
                speech.state == "failed" -> listOf("Try again" to { speech.download() })
                speech.networkCosts -> listOf("Download now" to { speech.download(true) }, "Wait for Wi-Fi" to { speech.download() })
                else -> listOf("Download" to { speech.download() })
            }
            for ((name, action) in choices) {
                MenuChoice(name) {
                    expanded = false
                    action()
                }
            }
        }
    }
}
