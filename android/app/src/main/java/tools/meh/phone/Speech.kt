package tools.meh.phone

import android.Manifest
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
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
    }

    class Field(val draft: String, val selected: (String) -> JSONObject?, val place: (String, Int) -> Unit)

    private val silence = List(4) { 0f }
    private var model by mutableStateOf(JSONObject())
    val state get() = model.str("state")
    val size get() = model.str("size")
    val percent get() = model.optInt("percent")
    val why get() = model.str("why")
    val summary get() = when (state) {
        "getting" -> "$percent%"
        "waits" -> "Waiting"
        "failed" -> "Failed"
        "here" -> "On"
        else -> "Off"
    }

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
    private var watching = false

    private fun does(action: String, vararg args: Pair<String, Any?>) {
        if (gateway.phone != 0L) Native.speech(gateway.phone, json("does" to action, *args).toString())
    }

    private fun watchNetwork() {
        val manager = gateway.context.getSystemService(ConnectivityManager::class.java) ?: return
        manager.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                if (!capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)) return
                val costs = !capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                gateway.scope.launch {
                    if (costs != networkCosts) {
                        networkCosts = costs
                        does("network", "costs" to costs)
                    }
                }
            }
        })
        watching = true
    }

    fun front() {
        inFront = true
        if (!watching) watchNetwork()
        does("front")
    }

    fun back() {
        inFront = false
        talk?.isOver = true
        recording?.cancel()
        does("back")
    }

    fun tight() = does("tight")

    fun model(event: JSONObject) {
        model = event
    }

    fun download(anyway: Boolean = false) = does("download", "anyway" to anyway)

    fun remove() {
        cancel()
        does("remove")
    }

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
        gateway.scope.launch {
            delay(200)
            if (session != talk) return@launch
            recording?.cancelAndJoin()
            if (session == talk) does("stop")
        }
    }

    fun leave(draft: String) {
        if (talk?.draft == draft) stop()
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
        finish()
        does("cancel")
    }

    private fun finish() {
        recording?.cancel()
        recording = null
        talk = null
    }

    fun hear(event: JSONObject) {
        val session = talk?.takeIf { it.number == event.optLong("talk") } ?: return
        val draft = session.draft
        when {
            event.has("level") -> if (!session.isOver) {
                levels = levels.drop(1) + event.getDouble("level").toFloat()
            }
            event.has("so_far") -> write(session, event.str("so_far"))
            event.has("text") -> {
                val text = event.str("text")
                if (text.isNotEmpty() || session.written != null) write(session, text)
                finish()
                val sends = session.sends
                if (sends != null && (!gateway.drafts[draft].isNullOrBlank() || !gateway.attached[draft].isNullOrEmpty())) {
                    sends()
                } else if (text.isEmpty()) {
                    gateway.trouble = "meh didn't hear any words."
                }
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
        val wrote = JSONObject(Native.write(ask.toString()) ?: return)
        val text = wrote.str("field")
        session.written = wrote.obj("written")
        gateway.type(session.draft, text)
        focused?.place?.invoke(text, wrote.getInt("cursor"))
    }

    companion object {
        const val denied = "meh can't hear you. Allow the microphone in Settings."
    }
}
