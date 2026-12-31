package tools.meh.phone

import android.Manifest
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.*
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class Stop(val isOff: Boolean, val act: () -> Unit)

val besideTalk = 8.dp

@Composable
fun Composer(
    gateway: Gateway,
    draft: String,
    prompt: String,
    column: ReadingColumn,
    canSend: Boolean,
    project: String? = null,
    most: Int? = null,
    stop: Stop? = null,
    send: () -> Unit
) {
    val speech = gateway.speech
    val words = gateway.drafts[draft].orEmpty()
    val isTalking = speech.talks(draft)
    val isTyping = speech.isOff || gateway.isTyping
    val isOff = !canSend || !gateway.canSend(draft)
    val hasSomething = !gateway.isEmpty(draft)
    val keyboard = LocalFocusManager.current
    val softwareKeyboard = LocalSoftwareKeyboardController.current
    val focus = remember { FocusRequester() }
    var opensKeyboard by remember { mutableStateOf(gateway.shotTypes != null) }
    var isOverX by remember { mutableStateOf(false) }
    var asksForSpeech by remember { mutableStateOf(false) }
    var box by remember { mutableStateOf(Rect.Zero) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { canHear ->
        if (canHear) speech.listen(draft) else gateway.toast("cant", Speech.denied)
    }
    val moves = if (LocalStill.current) 0 else Motion.usual

    fun askToHear() = permission.launch(Manifest.permission.RECORD_AUDIO)

    fun sendAll() = speech.send(draft, send)

    fun type() {
        opensKeyboard = true
        gateway.compose(typing = true)
    }

    fun tap() {
        if (speech.state == "here") speech.tap(draft, ::askToHear) else asksForSpeech = true
    }

    fun talk() {
        keyboard.clearFocus()
        gateway.compose(typing = false)
        tap()
    }

    val covered = LocalCovered.current
    LaunchedEffect(gateway.typesIn, draft, covered) {
        if (covered || gateway.typesIn != draft) return@LaunchedEffect
        gateway.typesIn = null
        speech.keep(draft)
        type()
    }

    DisposableEffect(Unit) { onDispose { speech.leave(draft) } }
    if (gateway.shot != null && gateway.says != null) LaunchedEffect(Unit) { tap() }
    if (asksForSpeech) OfferSpeech(speech) { asksForSpeech = false }

    Column(
        Modifier.fillMaxWidth().padding(horizontal = column.besideGround).padding(top = 6.dp, bottom = column.besideGround)
    ) {
        if (!isTyping && words.isNotBlank()) {
            YourWords(words, most, Modifier.weight(1f, fill = false).padding(bottom = 14.dp)) {
                speech.keep(draft)
                type()
            }
        }
        Column(
            Modifier.onGloballyPositioned { box = it.boundsInWindow() },
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            ReplyRow(gateway, draft)
            ArtifactOriginRow(gateway, draft)
            AttachedRow(gateway, draft)
            Row(verticalAlignment = Alignment.Bottom) {
                if (!speech.isOff) {
                    when {
                        isTyping -> RoundButton("mic", "Talk", action = ::talk)
                        isTalking -> RoundButton("x", "Throw away", isOverX, speech::throwAway)
                        else -> RoundButton("keyboard", "Type", action = ::type)
                    }
                    Spacer(Modifier.width(besideTalk))
                }
                AnimatedContent(
                    isTyping, Modifier.weight(1f),
                    transitionSpec = {
                        fadeIn(tween(moves, easing = Motion.curve)) togetherWith
                            fadeOut(tween(moves, easing = Motion.curve)) using SizeTransform(clip = false) { _, _ -> snap() }
                    },
                    contentAlignment = Alignment.BottomStart
                ) { types ->
                    if (types) {
                        TypeBox(gateway, draft, project, prompt, most, box, focus) {
                            if (stop != null && !hasSomething) {
                                StopButton(stop.isOff, isWithin = true, stop.act)
                            } else {
                                SendButton(isOff, isWithin = true, ::sendAll)
                            }
                        }
                        if (opensKeyboard) LaunchedEffect(Unit) {
                            withFrameNanos {}
                            focus.requestFocus()
                            softwareKeyboard?.show()
                            opensKeyboard = false
                        }
                    } else {
                        TalkButton(
                            speech, draft, isOff, { isOverX = it }, ::tap,
                            press = { speech.press(draft, ::askToHear) },
                            letGo = { heldMs ->
                                if (speech.state == "here") speech.letGo(heldMs, if (canSend) send else null)
                                else asksForSpeech = true
                            },
                            send = ::sendAll
                        )
                    }
                }
                AnimatedVisibility(
                    !isTyping && !isTalking && (hasSomething || stop != null),
                    enter = fadeIn(tween(moves, easing = Motion.curve)) + expandHorizontally(tween(moves, easing = Motion.curve)),
                    exit = fadeOut(tween(moves, easing = Motion.curve)) + shrinkHorizontally(tween(moves, easing = Motion.curve))
                ) {
                    Box(Modifier.padding(start = besideTalk)) {
                        if (hasSomething || stop == null) SendButton(isOff, action = ::sendAll)
                        else StopButton(stop.isOff, action = stop.act)
                    }
                }
            }
        }
    }
}

@Composable
private fun ArtifactOriginRow(gateway: Gateway, draft: String) {
    val origin = gateway.artifactOrigin[draft] ?: return
    val look = LocalLook.current
    val shape = RoundedCornerShape(Rounded.card)
    Row(
        Modifier.fillMaxWidth().clip(shape).background(look.raise2, shape).padding(start = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon("layout-grid", 14.dp, look.faint)
        Text("From artifact", style = Type.note, color = look.quiet, maxLines = 1)
        Text(
            origin.name,
            Modifier.weight(1f),
            style = Type.control,
            color = look.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        IconButton("x", "Remove artifact attribution") { gateway.clearArtifactOrigin(draft) }
    }
}

@Composable
private fun ReplyRow(gateway: Gateway, draft: String) {
    val reply = gateway.replyTo[draft] ?: return
    val look = LocalLook.current
    val shape = RoundedCornerShape(Rounded.card)
    val isFile = reply.icon != null
    val snapshot by produceState<Bitmap?>(null, reply.snapshotPath) {
        val path = reply.snapshotPath
        value = if (path != null) {
            withContext(Dispatchers.IO) {
                runCatching { ImageDecoder.decodeBitmap(ImageDecoder.createSource(File(path))) }.getOrNull()
            }
        } else null
    }
    Row(
        Modifier.fillMaxWidth().clip(shape).background(look.raise2, shape).padding(start = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Row(
            Modifier.weight(1f).press { if (reply.canJump) gateway.jumpToReply(draft) }.semantics(mergeDescendants = true) {
                contentDescription = reply.accessibleLabel
            },
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Icon("reply", 14.dp, look.faint)
            val preview = snapshot
            if (preview != null) {
                Image(
                    preview.asImageBitmap(), null,
                    Modifier.size(20.dp).clip(RoundedCornerShape(4.dp)),
                    contentScale = ContentScale.Crop
                )
            } else if (reply.icon != null) {
                Icon(reply.icon, 13.dp, look.faint)
            }
            Text(
                reply.title,
                style = if (isFile) Type.control else Type.note,
                color = if (isFile) look.quiet else look.faint,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            if (reply.detail != null) {
                Text(
                    "· ${reply.detail}",
                    style = Type.note,
                    color = look.faint,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
            if (reply.snippet.isNotEmpty()) {
                Text(
                    reply.snippet,
                    Modifier.weight(1f),
                    style = Type.control,
                    color = look.quiet,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
        IconButton("x", "Cancel reply") { gateway.clearReply(draft) }
    }
}
