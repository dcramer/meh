package tools.meh.phone

import android.text.format.DateFormat
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.unit.dp
import java.util.Date
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

@Composable
fun ThreadComposer(gateway: Gateway, thread: String, joined: Boolean) {
    val info = gateway.info(thread)
    val agent = info?.str("agent").orEmpty().ifEmpty { "the agent" }
    val prompt = when {
        info == null -> "Reply"
        !info.isNull("goes_out_at_ms") -> {
            val time = DateFormat.getTimeFormat(gateway.context).format(Date(info.getLong("goes_out_at_ms")))
            "Reply. It'll go out at $time"
        }
        info.bool("question") -> "Answer $agent"
        else -> "Reply to $agent"
    }
    key(thread) {
        MessageBox(
            gateway, thread, prompt, gateway.models.obj(thread),
            joined = joined, stoppable = info?.bool("stoppable") == true
        )
    }
}

@Composable
fun MessageBox(
    gateway: Gateway,
    draft: String,
    prompt: String,
    models: JSONObject?,
    joined: Boolean = false,
    stoppable: Boolean = false,
    project: String? = null,
    started: (String) -> Unit = {}
) {
    val look = LocalLook.current
    var sending by remember { mutableStateOf(false) }
    var justSent by remember { mutableStateOf(false) }
    var stopping by remember(stoppable) { mutableStateOf(false) }
    val words = gateway.drafts[draft].orEmpty()
    val files = gateway.attached[draft].orEmpty()
    val focus = remember(draft) { FocusRequester() }
    val talk = gateway.speech.talk?.takeIf { it.draft == draft }
    val canSend = if (talk != null) talk.sends == null else words.isNotBlank() || files.isNotEmpty()

    fun send(text: String, forShot: Boolean = false) {
        if (sending) return
        val attachments = gateway.attached[draft].orEmpty()
        sending = true
        gateway.keepDrafts()
        gateway.trouble = null
        justSent = true
        gateway.scope.launch {
            delay(500)
            justSent = false
        }
        gateway.scope.launch {
            try {
                val request = if (project == null) {
                    json("ask" to "say", "thread" to draft)
                } else {
                    json("ask" to "start", "project" to project)
                }
                val answer = gateway.request(request.put("text", text).put("attached", JSONArray(attachments)))
                if (attachments.isNotEmpty()) {
                    gateway.attached[draft] = gateway.attached[draft].orEmpty() - attachments.toSet()
                }
                if (project != null && answer is String) {
                    gateway.lastProject = project
                    if (gateway.drafts[draft] == text) gateway.type(draft, "")
                    started(answer)
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                gateway.trouble = error.message
            } finally {
                sending = false
                if (forShot) gateway.shotAnswered = true
            }
        }
    }

    if (project == null && gateway.loaded && gateway.pageWaiting[draft] == "no") {
        LaunchedEffect(gateway.shotSay) {
            val say = gateway.shotSay ?: return@LaunchedEffect
            if (!gateway.shotAnswered) {
                gateway.type(draft, say)
                send(say, forShot = true)
            }
        }
    }
    LaunchedEffect(stopping) {
        if (stopping) {
            delay(5000)
            stopping = false
        }
    }

    BoxWithConstraints(
        Modifier.widthIn(max = ReadingColumn.reading + ReadingColumn.wide.margin * 2).fillMaxWidth()
    ) {
        val gap = ReadingColumn.within(maxWidth).besideGround
        val top = if (joined) 0.dp else Rounded.frame
        val shape = RoundedCornerShape(top, top, Rounded.frame, Rounded.frame)
        Column(
            Modifier.padding(start = gap, end = gap, top = if (joined) 0.dp else 6.dp, bottom = gap)
                .fillMaxWidth().clip(shape).background(look.raise)
        ) {
            if (joined) Spacer(Modifier.fillMaxWidth().height(1.dp).background(look.line))
            AttachedRow(gateway, draft, files)
            MessageField(
                gateway, draft, project, prompt, words, focus,
                Modifier.weight(1f, fill = false).fillMaxWidth()
                    .padding(start = 18.dp, end = 18.dp, top = 15.dp, bottom = 5.dp)
            )
            Row(
                Modifier.fillMaxWidth().padding(start = 5.dp, end = 3.dp, bottom = 7.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                AttachButton(gateway, draft)
                Box(Modifier.weight(1f)) {
                    if (models != null) ModelMenu(models) { profile, choice ->
                        if (project == null) {
                            gateway.act(draft, "choose", "choice" to choice)
                        } else {
                            gateway.trouble = null
                            gateway.ask("use_model", "profile" to profile, "choice" to choice)
                        }
                    }
                }
                TalkButton(gateway, draft, focus)
                if (stoppable && !canSend && !sending) {
                    StopButton(gateway.hasQueue, justSent || stopping) {
                        stopping = true
                        gateway.act(draft, "stop")
                    }
                } else {
                    SendButton(sending || !canSend) {
                        gateway.speech.send(draft) { send(gateway.drafts[draft].orEmpty()) }
                    }
                }
            }
        }
    }
}
