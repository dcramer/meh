package tools.meh.phone

import android.animation.ValueAnimator
import androidx.compose.animation.core.*
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.dp

private val slack = 12.dp

@Composable
fun TalkButton(
    speech: Speech,
    draft: String,
    isOff: Boolean,
    isOverX: (Boolean) -> Unit,
    tap: () -> Unit,
    press: () -> Unit,
    letGo: (Long) -> Unit,
    send: () -> Unit
) {
    val look = LocalLook.current
    val talk = speech.talk?.takeIf { it.draft == draft }
    val pressed by rememberUpdatedState(press)
    val released by rememberUpdatedState(letGo)
    var isTouched by remember { mutableStateOf(false) }
    if (talk != null && !talk.isOver) {
        val view = LocalView.current
        DisposableEffect(view) {
            val previous = view.keepScreenOn
            view.keepScreenOn = true
            onDispose { view.keepScreenOn = previous }
        }
    }
    DisposableEffect(Unit) {
        onDispose {
            isOverX(false)
            speech.losesTouch()
        }
    }
    val name = when {
        talk == null -> "Talk"
        talk.isOver -> "Writing it down"
        else -> "Stop listening"
    }
    Box(Modifier.fillMaxWidth().height(Size.talk), contentAlignment = Alignment.CenterEnd) {
        Box(
            Modifier.fillMaxSize().graphicsLayer { alpha = if (isTouched && talk == null) 0.7f else 1f }
                .background(if (talk == null) look.raise2 else look.raise, CircleShape)
                .semantics {
                    role = Role.Button
                    contentDescription = name
                    if (speech.state == "getting") stateDescription = "Downloading, ${speech.percent}%"
                    onClick(if (talk == null) "listen. Hold it to send when you let go" else null) {
                        tap()
                        true
                    }
                }
                .pointerInput(speech) {
                    val half = Size.talk.toPx() / 2
                    val x = Rect(Offset(-besideTalk.toPx() - half, half), half + slack.toPx())
                    awaitEachGesture {
                        val down = awaitFirstDown()
                        down.consume()
                        isTouched = true
                        pressed()
                        var touch = down
                        var isLost: Boolean
                        do {
                            touch = awaitPointerEvent().changes.first { it.id == down.id }
                            isLost = touch.isConsumed
                            touch.consume()
                            isOverX(touch.pressed && speech.talk != null && touch.position in x)
                        } while (touch.pressed && !isLost)
                        isTouched = false
                        isOverX(false)
                        when {
                            isLost -> speech.losesTouch()
                            speech.talk != null && touch.position in x -> speech.throwAway()
                            else -> released(touch.uptimeMillis - down.uptimeMillis)
                        }
                    }
                },
            contentAlignment = Alignment.Center
        ) {
            when {
                talk == null -> Row(
                    Modifier.clearAndSetSemantics {},
                    horizontalArrangement = Arrangement.spacedBy(9.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon("mic", 20.dp, look.text)
                        if (speech.state == "getting") Ring(speech.percent, Modifier.matchParentSize().requiredSize(32.dp))
                    }
                    Text("Talk", style = Type.talk, color = look.text)
                }
                talk.isOver -> Spinner()
                else -> Meter(speech.levels)
            }
        }
        if (talk != null) {
            Box(Modifier.padding(end = (Size.talk - Size.row) / 2)) { SendButton(isOff, Size.row, send) }
        }
    }
}

@Composable
private fun Ring(percent: Int, modifier: Modifier) {
    val color = LocalLook.current.quiet
    val sweep by animateFloatAsState(
        3.6f * percent,
        tween(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    )
    Canvas(modifier) { drawArc(color, -90f, sweep, false, style = Stroke(2.dp.toPx(), cap = StrokeCap.Round)) }
}

@Composable
private fun Meter(levels: List<Float>) {
    Row(horizontalArrangement = Arrangement.spacedBy(3.dp), verticalAlignment = Alignment.CenterVertically) {
        for (level in levels) {
            val height by animateDpAsState(
                (4 + 22 * level).dp,
                tween(if (LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
            )
            Spacer(Modifier.width(3.dp).height(height).background(LocalLook.current.text, CircleShape))
        }
    }
}

@Composable
private fun Spinner() {
    if (LocalStill.current || !ValueAnimator.areAnimatorsEnabled()) {
        Icon("loader-circle", 20.dp)
    } else {
        val angle by rememberInfiniteTransition().animateFloat(
            0f, 360f, infiniteRepeatable(tween(1600, easing = LinearEasing))
        )
        Icon("loader-circle", 20.dp, modifier = Modifier.rotate(angle))
    }
}

@Composable
fun OfferSpeech(speech: Speech, dismiss: () -> Unit) {
    val look = LocalLook.current
    val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
    LaunchedEffect(speech.state) { if (speech.state == "here") dismiss() }
    val (title, about) = when (speech.state) {
        "waits" -> "Speech to text waits for Wi-Fi" to "It's ${speech.size}."
        "getting" -> "Downloading speech to text, ${speech.percent}%" to "It goes on while meh is open."
        "failed" -> "Couldn't download speech to text" to speech.why
        else -> "Talk instead of typing" to
            "meh downloads a model, ${speech.size}, and runs it on this $device. Your voice never leaves it."
    }
    val choices = when (speech.state) {
        "waits" -> listOf("Download now" to { speech.download(true) }, "Don't download" to speech::remove)
        "getting" -> listOf("Stop downloading" to speech::remove)
        "failed" -> listOf("Try again" to { speech.download() })
        else -> if (speech.networkCosts) {
            listOf("Download now" to { speech.download(true) }, "Wait for Wi-Fi" to { speech.download() })
        } else {
            listOf("Download" to { speech.download() })
        }
    }
    Sheet(dismiss) {
        Text(
            title, Modifier.padding(horizontal = 16.dp).semantics { heading() },
            style = Type.barTitle, color = look.text
        )
        Text(
            about, Modifier.padding(horizontal = 16.dp).padding(top = 6.dp, bottom = 10.dp),
            style = Type.reading, color = look.quiet
        )
        for ((name, action) in choices) {
            MenuChoice(name) {
                dismiss()
                action()
            }
        }
        Spacer(Modifier.height(10.dp))
    }
}
