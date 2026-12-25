package tools.meh.phone

import android.Manifest
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.compose.runtime.*
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

class Speech(private val gateway: Gateway) {
    class Talk(val number: Long, val draft: String, val selected: JSONObject?) {
        var written: JSONObject? = null
        var isOver by mutableStateOf(false)
        var sends by mutableStateOf<(() -> Unit)?>(null)
        var sendsOnlyWords = false
    }

    class Field(val draft: String, val selected: (String) -> JSONObject?, val place: (String, Int) -> Unit)

    private val silence = List(23) { 0f }
    private var choice by mutableStateOf(JSONObject())
    val engines get() = choice.rows("engines")
    val isOff get() = choice.str("used") == "off"
    val summary get() = choice.str("summary")
    private val fetched get() = engines.find { it.str("state").isNotEmpty() }
    private val offered get() = fetched ?: engines.find { it.str("engine") == choice.str("offers") }
    val state get() = when {
        gateway.says != null || choice.str("used") !in listOf("", "off") -> "here"
        else -> fetched?.str("state") ?: "off"
    }
    val size get() = offered?.str("size").orEmpty()
    val percent get() = fetched?.optInt("percent") ?: 0
    val why get() = fetched?.str("line").orEmpty()

    var networkCosts by mutableStateOf(true)
        private set
    var talk by mutableStateOf<Talk?>(null)
        private set
    var levels by mutableStateOf(silence)
        private set
    var field: Field? = null
    private var talks = 0L
    private var recording: Job? = null
    private val microphone = Mutex()
    private var inFront = false
    private var isHeld = false
    var pretended: PretendTalk? = null
        private set

    private fun does(action: String, vararg args: Pair<String, Any?>) {
        if (gateway.phone != 0L) Native.speech(gateway.phone, json("does" to action, *args).toString())
    }

    fun network(costs: Boolean) {
        if (costs == networkCosts) return
        networkCosts = costs
        does("network", "costs" to costs)
    }

    fun front() {
        inFront = true
        does("front")
    }

    fun back() {
        inFront = false
        talk?.isOver = true
        isHeld = false
        recording?.cancel()
        does("back")
    }

    fun tight() = does("tight")

    fun hearChoice(event: JSONObject) {
        choice = event
    }

    fun pick(engine: String, anyway: Boolean = false) {
        if (engine == "off") cancel() else stop()
        does("pick", "engine" to engine, "anyway" to anyway)
    }

    fun download(anyway: Boolean = false) {
        pick(offered?.str("engine") ?: return, anyway)
    }

    fun dontGet() = does("dont_get")

    fun talks(draft: String) = talk?.draft == draft

    fun press(draft: String, askToHear: () -> Unit) {
        if (talk != null) return stop()
        if (state != "here") return
        gateway.trouble = null
        if (gateway.says == null && !canHear()) return askToHear()
        listen(draft)
        isHeld = true
    }

    fun letGo(heldMs: Long, sends: (() -> Unit)?) {
        val draft = talk?.draft
        if (!isHeld || draft == null) return
        isHeld = false
        if (heldMs < aTapMs) return
        if (sends == null) return stop()
        talk?.sendsOnlyWords = true
        send(draft, sends)
    }

    fun tap(draft: String, askToHear: () -> Unit) {
        press(draft, askToHear)
        isHeld = false
    }

    fun losesTouch() {
        if (isHeld) stop()
    }

    private fun canHear() =
        gateway.context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    fun listen(draft: String) {
        if (!inFront || talk != null || state != "here") return
        gateway.trouble = null
        levels = silence
        val typed = gateway.drafts[draft].orEmpty()
        val focused = field?.takeIf { it.draft == draft }
        val selected = focused?.selected?.invoke(typed)
        val session = Talk(++talks, draft, selected)
        talk = session
        focused?.place?.invoke(typed, selected?.getInt("end") ?: typed.encodeToByteArray().size)
        gateway.says?.let { says ->
            pretended = PretendTalk(says, gateway.scope) { hear(it.put("talk", session.number)) }
            return
        }
        does("start", "talk" to session.number)
        recording = gateway.scope.launch {
            try {
                withContext(Dispatchers.IO) {
                    microphone.withLock { record() }
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                if (session == talk) {
                    gateway.trouble = if (error is SecurityException) denied else "Couldn't use the microphone."
                    cancel()
                }
            }
        }
    }

    private suspend fun record() {
        if (gateway.context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            throw SecurityException()
        }
        val channel = AudioFormat.CHANNEL_IN_MONO
        val format = AudioFormat.ENCODING_PCM_16BIT
        val rate = 16000
        val input = ShortArray(rate / 25)
        val samples = FloatArray(input.size)
        val size = maxOf(AudioRecord.getMinBufferSize(rate, channel, format), input.size * 4)
        val audio = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, rate, channel, format, size)
        try {
            audio.startRecording()
            check(audio.recordingState == AudioRecord.RECORDSTATE_RECORDING)
            while (currentCoroutineContext().isActive) {
                val count = audio.read(input, 0, input.size)
                currentCoroutineContext().ensureActive()
                check(count > 0)
                for (i in 0 until count) samples[i] = input[i] / 32768f
                Native.hear(gateway.phone, if (count == samples.size) samples else samples.copyOf(count), rate)
            }
        } finally {
            audio.release()
        }
    }

    fun stop() {
        val session = talk ?: return
        if (session.isOver) return
        session.isOver = true
        isHeld = false
        gateway.scope.launch {
            delay(200)
            if (session != talk) return@launch
            recording?.cancelAndJoin()
            if (session == talk) pretended?.end() ?: does("stop")
        }
    }

    fun leave(draft: String) {
        if (talks(draft)) stop()
    }

    fun keep(draft: String) {
        if (!talks(draft)) return
        talk?.sends = null
        stop()
    }

    fun send(draft: String, sends: () -> Unit) {
        val session = talk?.takeIf { it.draft == draft } ?: return sends()
        session.sends = sends
        stop()
    }

    fun throwAway() {
        val session = talk ?: return
        if (session.written != null) write(session, "")
        cancel()
    }

    fun cancel() {
        if (talk == null) return
        pretended?.throwAway()
        finish()
        does("cancel")
    }

    private fun finish() {
        recording?.cancel()
        recording = null
        pretended = null
        isHeld = false
        talk = null
    }

    fun hear(event: JSONObject) {
        val session = talk?.takeIf { it.number == event.optLong("talk") } ?: return
        when {
            event.has("level") -> if (!session.isOver) {
                levels = levels.drop(1) + event.getDouble("level").toFloat()
            }
            event.has("so_far") -> write(session, event.str("so_far"))
            event.has("text") -> {
                val text = event.str("text")
                if (text.isNotEmpty() || session.written != null) write(session, text)
                finish()
                if (text.isEmpty()) does("no_words", "listener" to "nemotron")
                val hasWhatToSend = if (session.sendsOnlyWords) text.isNotEmpty() else !gateway.isEmpty(session.draft)
                if (hasWhatToSend) session.sends?.invoke()
            }
            event.has("failed") -> {
                gateway.trouble = event.str("failed")
                finish()
            }
        }
    }

    private fun write(session: Talk, said: String) {
        val typed = gateway.drafts[session.draft].orEmpty()
        val focused = field?.takeIf { it.draft == session.draft }
        val ask = json("said" to said, "field" to typed)
        if (session.written != null) ask.put("written", session.written) else ask.put("selected", session.selected)
        ask.put("cursor", focused?.selected?.invoke(typed))
        val wrote = JSONObject(Native.write(gateway.phone, ask.toString()) ?: return)
        val text = wrote.str("field")
        session.written = wrote.obj("written")
        gateway.type(session.draft, text)
        focused?.place?.invoke(text, wrote.getInt("cursor"))
    }

    companion object {
        private const val aTapMs = 700L
        const val denied = "meh can't hear you. Allow the microphone in Settings."
    }
}
