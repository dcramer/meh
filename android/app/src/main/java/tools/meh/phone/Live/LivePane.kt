package tools.meh.phone

import android.animation.ValueAnimator
import android.graphics.Bitmap
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LifecycleResumeEffect
import java.io.File
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.supervisorScope
import kotlinx.coroutines.withContext
import org.json.JSONObject

private val watches = AtomicLong()

@Composable
fun LivePane(
    gateway: Gateway,
    thread: String,
    screen: JSONObject,
    around: AroundPanel,
    showMessage: () -> Unit
) {
    val context = LocalContext.current
    val look = LocalLook.current
    val by = screen.str("by")
    val id = screen.str("id")
    val ref = remember(by, id) { json("by" to by, "id" to id) }
    val screens = gateway.screens?.takeIf { it.str("thread") == thread }
    val current = screens?.rows("open")?.find { it.str("by") == by && it.str("id") == id }
    val closed = screens != null && current == null
    var title by remember { mutableStateOf(screen.str("title")) }
    if (current != null) SideEffect { title = current.str("title") }
    val send: (JSONObject) -> Unit = remember(gateway, thread, ref) {
        { input ->
            gateway.ask("use_screen", "thread" to thread, "screen" to ref, "inputs" to listOf(input))
        }
    }
    val picture = remember(context, send) { LivePicture(context, gateway::glass, send) }
    val glass = picture.glass
    val isCalm = LocalStill.current || !ValueAnimator.areAnimatorsEnabled()
    DisposableEffect(picture) {
        picture.opens("thread" to thread, "by" to by, "id" to id, "is_calm" to isCalm)
        val moved = { picture.does("goes") }
        gateway.glassMoved = moved
        onDispose { if (gateway.glassMoved === moved) gateway.glassMoved = null }
    }
    BackHandler(glass.note != null) { picture.does("closes") }
    val press: (JSONObject, JSONObject?) -> Unit = { button, choice ->
        val words = listOfNotNull(choice, button).firstNotNullOfOrNull { it.str("say").ifEmpty { null } }
        if (words == null) {
            val input = json("do" to "press", "button" to button.str("id"))
            send(if (choice == null) input else input.put("choice", choice.str("id")))
        } else {
            gateway.say(thread, words)
            showMessage()
        }
    }
    val count = gateway.attached[thread].orEmpty().size
    var before by remember { mutableIntStateOf(count) }
    LaunchedEffect(count) {
        if (count > before) showMessage()
        before = count
    }
    var slow by remember { mutableStateOf(false) }
    var video by remember { mutableStateOf(true) }
    LaunchedEffect(Unit) {
        delay(500)
        slow = true
    }

    val texture = picture.texture
    if (texture != null && !closed) {
        LifecycleResumeEffect(texture, video) {
            val watching = watches.incrementAndGet()
            val film = Film(texture, { bitmap, width, height ->
                picture.show(bitmap, width, height)
                gateway.liveReady = true
            }, { video = false })
            gateway.frame = { number, bytes, isVideo, whole, width, height ->
                if (number == watching) film.take(bytes, isVideo, whole, width, height)
            }
            gateway.ask("watch", "thread" to thread, "screen" to ref, "watching" to watching, "takes_video" to video)
            onPauseOrDispose {
                gateway.frame = null
                gateway.liveReady = false
                gateway.ask("unwatch", "watching" to watching)
                film.close()
                picture.stop()
            }
        }
    }

    Column(Modifier.fillMaxSize().background(look.ink)) {
        PanelHeader(around, title, if (closed) "Closed" else current?.str("about").orEmpty())
        LiveBar(current, glass.above, send, press)
        Box(
            Modifier.fillMaxWidth().weight(1f).padding(horizontal = 6.dp)
                .background(look.raise, RoundedCornerShape(Rounded.control)),
            contentAlignment = Alignment.Center
        ) {
            val tones = look.tones
            AndroidView(factory = { picture }, modifier = Modifier.fillMaxSize()) {
                it.contentDescription = title
                it.isEnabled = !closed
                it.looksLike(tones)
            }
            if (slow && !picture.hasPicture && !closed) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    PanelLoading(Modifier.size(22.dp))
                    Text("Starting", style = Type.control, color = look.quiet)
                }
            }
            glass.note?.let { line ->
                Note(line, picture, Modifier.align(Alignment.BottomCenter)) { text ->
                    try {
                        gateway.request(json("ask" to "send_note", "thread" to thread, "text" to text))
                    } catch (error: CancellationException) {
                        throw error
                    } catch (error: Exception) {
                        gateway.toast("failed", error.message ?: "Couldn't send that note.")
                    }
                }
            }
        }
        if (glass.note != null) Spacer(Modifier.height(6.dp))
        else Dock(picture) { picture.snapshot()?.let { gateway.attachScreen(thread, it) } }
    }
}

internal fun Bitmap.asJpeg(cache: File): File {
    val file = File.createTempFile("attached-", null, cache)
    try {
        file.outputStream().use { check(compress(Bitmap.CompressFormat.JPEG, 85, it)) }
    } catch (error: Exception) {
        file.delete()
        throw error
    }
    return file
}

private fun Gateway.attachScreen(thread: String, image: Bitmap) {
    val (version, queued) = beginPending(thread, listOf("screen.jpg" to true))
    val pending = queued.first()
    scope.launch {
        try {
            val file = supervisorScope {
                val worker = async(Dispatchers.IO) {
                    val out = image.asJpeg(context.cacheDir)
                    if (!isActive) {
                        out.delete()
                        ensureActive()
                    }
                    out
                }
                setPendingCancel(thread, pending.id) { worker.cancel() }
                worker.await()
            }
            if (!isPending(thread, pending.id)) {
                file.delete()
                return@launch
            }
            val attachedId = attach(thread, "screen.jpg", file, version)
            if (attachedId != null && !isPending(thread, pending.id)) {
                detach(thread, attachedId)
            }
        } catch (_: CancellationException) {
            Unit
        } catch (_: Exception) {
            if (isPending(thread, pending.id)) {
                toast("failed", "Couldn't attach that picture.")
            }
        } finally {
            finishPending(thread, pending.id)
        }
    }
}

@Composable
private fun LiveBar(
    screen: JSONObject?,
    above: List<String>,
    send: (JSONObject) -> Unit,
    press: (JSONObject, JSONObject?) -> Unit
) {
    val buttons = screen?.rows("buttons").orEmpty().filter { it.str("id") in above }
    val address = screen?.takeUnless { it.isNull("address") }?.str("address")
    val lacks = screen?.str("lacks").orEmpty()
    val signs = if (lacks.isEmpty()) 0 else 1
    BoxWithConstraints(Modifier.fillMaxWidth().padding(6.dp)) {
        val separate = address != null && maxWidth < Size.row * (signs + minOf(buttons.size, 3)) + 128.dp
        val space = if (address == null || separate) maxWidth else maxWidth - 128.dp
        val slots = ((space / Size.row).toInt() - signs).coerceAtLeast(1)
        val shown = if (buttons.size <= slots) buttons.size else slots - 1
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(Modifier.fillMaxWidth().heightIn(min = Size.row), verticalAlignment = Alignment.CenterVertically) {
                if (address == null) Spacer(Modifier.weight(1f))
                if (lacks.isNotEmpty()) WhatItLacks(lacks)
                buttons.take(shown).forEach { button ->
                    key(button.str("id")) { LiveButton(button, press) }
                }
                if (shown < buttons.size) {
                    var more by remember { mutableStateOf(false) }
                    Box {
                        IconButton("ellipsis", "More") { more = true }
                        Menu(more, { more = false }) {
                            buttons.drop(shown).forEach { button ->
                                ButtonOptions(button) { choice ->
                                    more = false
                                    press(button, choice)
                                }
                            }
                        }
                    }
                }
                if (address != null) {
                    if (separate) Spacer(Modifier.weight(1f))
                    else Address(address, Modifier.weight(1f).padding(horizontal = 4.dp), send)
                }
            }
            if (address != null && separate) Address(address, Modifier.fillMaxWidth(), send)
        }
    }
}

@Composable
private fun ButtonOptions(button: JSONObject, choose: (JSONObject?) -> Unit) {
    val choices = button.rows("choices")
    if (choices.isEmpty()) {
        MenuChoice(button.str("name")) { choose(null) }
    } else {
        MenuTitle(button.str("name"))
        MenuChoices(choices, choose)
    }
}

@Composable
private fun WhatItLacks(words: String) {
    var expanded by remember { mutableStateOf(false) }
    Box {
        IconButton("triangle-alert", words, color = LocalLook.current.needsYou) { expanded = true }
        Menu(expanded, { expanded = false }) { MenuTitle(words) }
    }
}

@Composable
private fun LiveButton(button: JSONObject, press: (JSONObject, JSONObject?) -> Unit) {
    var expanded by remember { mutableStateOf(false) }
    Box {
        IconButton(button.str("icon"), button.str("name"), button.bool("on")) {
            if (button.rows("choices").isEmpty()) press(button, null) else expanded = true
        }
        Menu(expanded, { expanded = false }) {
            ButtonOptions(button) { choice ->
                expanded = false
                press(button, choice)
            }
        }
    }
}

@Composable
private fun Address(address: String, modifier: Modifier, send: (JSONObject) -> Unit) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    var typed by remember(address) { mutableStateOf(address) }
    BasicTextField(
        typed, { typed = it },
        modifier.height(Size.row).background(look.raise2, RoundedCornerShape(Rounded.control))
            .padding(horizontal = 12.dp).semantics { contentDescription = "Address" },
        singleLine = true,
        textStyle = Type.control.copy(color = look.text),
        cursorBrush = SolidColor(look.text),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = {
            send(json("do" to "go", "to" to typed))
            focus.clearFocus()
        }),
        decorationBox = { field ->
            Box(contentAlignment = Alignment.CenterStart) {
                if (typed.isEmpty()) Text("Open a port or a URL", style = Type.control, color = look.quiet)
                field()
            }
        }
    )
}
