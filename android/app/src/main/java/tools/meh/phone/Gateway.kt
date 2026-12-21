package tools.meh.phone

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.runtime.*
import java.io.File
import java.util.TimeZone
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject

fun json(vararg pairs: Pair<String, Any?>) = JSONObject().apply {
    for ((key, value) in pairs) put(key, when (value) {
        null -> JSONObject.NULL
        is Collection<*> -> JSONArray(value)
        else -> value
    })
}

fun JSONObject.str(key: String) = if (isNull(key)) "" else optString(key)
fun JSONObject.bool(key: String) = optBoolean(key)
fun JSONObject.obj(key: String): JSONObject? = optJSONObject(key)
fun JSONObject.rows(key: String): List<JSONObject> {
    val list = optJSONArray(key) ?: return emptyList()
    return List(list.length()) { list.getJSONObject(it) }
}

internal fun JSONObject.strings(key: String): List<String> {
    val values = optJSONArray(key) ?: return emptyList()
    return List(values.length()) { values.getString(it) }
}

class Gateway(val context: Context, intent: Intent) : Native.Listener {
    val scope = CoroutineScope(Dispatchers.Main + SupervisorJob())
    private val extras = if (BuildConfig.DEBUG) intent.extras else null
    val shot = extras?.getString("MehShot")
    private val look = extras?.getString("MehLook")
    val thread = extras?.getString("MehThread") ?: extras?.getString("MehShotThread")
    val typed = extras?.getString("MehShotTyped") ?: extras?.getString("MehTyped")
    private val mock = extras?.getString("MehMock")?.takeIf { it.isNotEmpty() }
    private val testing = shot != null || mock != null
    val shotSay = if (testing) extras?.getString("MehShotSay") else null
    var shotAnswered by mutableStateOf(false)
    private val preferences = context.getSharedPreferences(if (testing) "shots" else "phone", Context.MODE_PRIVATE)
    var theme by mutableStateOf(Theme.from(look ?: preferences.getString("theme", null)))
        private set

    fun chooseTheme(next: Theme) {
        theme = next
        preferences.edit().putString("theme", next.slug).apply()
    }

    var lastProject: String
        get() = preferences.getString("lastProject", "").orEmpty()
        set(value) { preferences.edit().putString("lastProject", value).apply() }

    var screens by mutableStateOf<JSONObject?>(null)
    var liveReady by mutableStateOf(false)
    var panelReady by mutableStateOf(false)
    var usage by mutableStateOf<JSONObject?>(null)
    var signIn by mutableStateOf<JSONObject?>(null)
    var callback by mutableStateOf<String?>(null)
    var you by mutableStateOf("")
    var isDemo by mutableStateOf(false)
        private set
    val mockShot = mock != null && shot != null
    val lock = PhoneLock(this)
    val speech = Speech(this)
    val notifications = Notifications(this)
    var state by mutableStateOf(JSONObject())
        private set
    var standing by mutableStateOf("starting")
        private set
    var why by mutableStateOf("")
        private set
    var name by mutableStateOf("")
        private set
    var start by mutableStateOf<JSONObject?>(null)
        private set
    var models by mutableStateOf(JSONObject())
        private set
    var skillsHeard by mutableIntStateOf(0)
        private set
    var found by mutableStateOf<JSONObject?>(null)
    var hasQueue by mutableStateOf(false)
        private set
    var trouble by mutableStateOf<String?>(null)
    var invited by mutableStateOf(extras?.getString("MehPair"))
    var goTo by mutableStateOf<String?>(null)
    var startOver by mutableStateOf<String?>(null)
    var panel by mutableStateOf<JSONObject?>(null)
    val pageWaiting = mutableStateMapOf<String, String>()
    val answered = mutableStateMapOf<String, Boolean>()
    val drafts = mutableStateMapOf<String, String>()
    val attached = mutableStateMapOf<String, List<JSONObject>>()
    var loaded by mutableStateOf(false)
    var runPage: ((String) -> Unit)? = null
    var pageAsked: ((JSONObject) -> Unit)? = null
    @Volatile var frame: ((Long, ByteArray, Boolean, Boolean, Int, Int) -> Unit)? = null
    private var pendingLink: Uri? = null
    private var sleep: Job? = null
    private var saving: Job? = null
    private val unsaved = mutableSetOf<String>()
    private var asked = 0L
    private val replies = mutableMapOf<Long, CompletableDeferred<Any?>>()
    internal val phone: Long

    init {
        val home = File(context.noBackupFilesDir, if (testing) "shots" else "phone")
        phone = Native.start(home.absolutePath, this)
        if (phone == 0L) {
            lock.failed()
            standing = "unpaired"
            trouble = "This phone couldn't start its connection."
        } else if (mock != null && shot != "pair") {
            val instant = extras?.getBoolean("MehMockInstant", shot != null) == true
            demo(mock, instant)
        }
    }

    private fun demo(scenario: String, instant: Boolean = false) {
        isDemo = true
        ask("mock", "scenario" to scenario, "instant" to instant)
    }

    val needsYou: List<String>
        get() {
            val waiting = state.optJSONArray("waiting") ?: return emptyList()
            return List(waiting.length()) { waiting.getString(it) }.filter { info(it) != null }
        }

    fun info(id: String) = state.obj("threads")?.obj(id)

    fun link(uri: Uri) {
        if (uri.scheme != "meh") return
        if (standing == "starting") {
            pendingLink = uri
            return
        }
        if (uri.host == "thread") {
            ask("open_link", "url" to uri.toString())
        } else if (standing == "unpaired" || standing == "removed") {
            when (uri.host) {
                "demo" -> demo(uri.path.orEmpty().trim('/').ifEmpty { "typical" })
                "pair" -> invited = uri.toString()
            }
        } else {
            trouble = "This phone is paired with ${name.ifEmpty { "a gateway" }} already. Unpair it in Settings first."
        }
    }

    fun front() {
        sleep?.cancel()
        ask("zone", "name" to TimeZone.getDefault().id)
        lock.front()
        speech.front()
    }

    fun back() {
        lock.back()
        speech.back()
        ask("in_back")
        keepDrafts()
        ask("leaving")
        sleep = scope.launch {
            delay(20_000)
            ask("falls_asleep")
        }
    }

    fun raiseFence() = Native.raiseFence(phone)

    fun ask(type: String, vararg pairs: Pair<String, Any?>) = ask(json("ask" to type, *pairs))

    fun ask(request: JSONObject) = Native.ask(phone, request.toString())

    suspend fun request(request: JSONObject): Any? = withContext(Dispatchers.Main.immediate) {
        check(phone != 0L) { "This phone couldn't start its connection." }
        val id = ++asked
        val reply = CompletableDeferred<Any?>()
        replies[id] = reply
        try {
            request.put("id", id)
            if ((request.optJSONArray("attached")?.length() ?: 0) > 0) {
                withContext(Dispatchers.Default) { ask(request) }
            } else {
                ask(request)
            }
            reply.await()
        } finally {
            replies.remove(id)
        }
    }

    fun type(key: String, text: String) {
        drafts[key] = text
        unsaved.add(key)
        saving?.cancel()
        saving = scope.launch {
            delay(400)
            keepDrafts()
        }
    }

    fun keepDrafts() {
        saving?.cancel()
        for (key in unsaved) ask("draft", "key" to key, "text" to drafts[key].orEmpty())
        unsaved.clear()
    }

    override fun see(watching: Long, bytes: ByteArray, isVideo: Boolean, isWhole: Boolean, width: Int, height: Int) {
        frame?.invoke(watching, bytes, isVideo, isWhole, width, height)
    }

    override fun hear(json: String) {
        val event = JSONObject(json)
        scope.launch { heard(event) }
    }

    private fun heard(event: JSONObject) {
        val key = event.str("key")
        val thread = event.str("thread")
        when (event.str("heard")) {
            "standing" -> {
                val previous = standing
                standing = event.str("standing")
                you = event.str("you")
                name = event.str("gateway")
                why = event.str("why")
                if (standing == "unpaired" || standing == "removed") {
                    if (previous != "starting") isDemo = false
                    notifications.clear()
                    speech.cancel()
                    usage = null
                    signIn = null
                    callback = null
                    screens = null
                    state = JSONObject()
                    start = null
                    models = JSONObject()
                    attached.clear()
                    pageWaiting.clear()
                    answered.clear()
                    found = null
                    panel = null
                    hasQueue = false
                }
                pendingLink?.let { pendingLink = null; link(it) }
            }
            "view" -> {
                state = event
                notifications.refresh()
            }
            "lock" -> lock.hear(event)
            "alert" -> notifications.alert(event)
            "speech_model" -> speech.model(event)
            "speech" -> speech.hear(event)
            "usage" -> usage = event
            "screens" -> screens = event
            "sign_in" -> signIn = event
            "chatgpt_callback" -> callback = event.str("back")
            "start" -> start = event
            "models" -> {
                val menus = event.rows("menus")
                val threads = event.obj("threads") ?: return
                models = JSONObject().apply {
                    for (id in threads.keys()) put(id, menus.getOrNull(threads.getInt(id)))
                }
            }
            "skills" -> skillsHeard++
            "page" -> runPage?.invoke(event.str("js"))
            "waiting" -> {
                pageWaiting[thread] = event.str("waiting")
                if (pageWaiting[thread] == "loading") hasQueue = false
            }
            "queues" -> hasQueue = event.bool("on")
            "reply" -> {
                val reply = replies[event.optLong("id")]
                if (!event.isNull("error")) {
                    val error = event.str("error")
                    if (reply == null) trouble = error else reply.completeExceptionally(IllegalStateException(error))
                } else {
                    reply?.complete(event.opt("ok").takeUnless { it == JSONObject.NULL })
                }
            }
            "open_link", "copy", "save" -> pageAsked?.invoke(event)
            "go" -> goTo = thread
            "start_over" -> startOver = event.str("project")
            "found" -> found = event
            "open_panel" -> panel = event
            "answered" -> answered[thread] = true
            "trouble" -> trouble = event.str("text")
            "drafts" -> {
                val saved = event.obj("drafts") ?: return
                drafts.keys.toList().filter { it !in unsaved && !saved.has(it) }.forEach(drafts::remove)
                for (id in saved.keys()) if (id !in unsaved) drafts[id] = saved.str(id)
            }
            "take", "put_back" -> {
                val typed = drafts[key].orEmpty()
                val words = event.str("words")
                val changed = if (event.str("heard") == "take") {
                    val start = typed.trimStart()
                    val remaining = start.removePrefix(words.trim())
                    if (start == remaining || remaining.firstOrNull()?.isLetterOrDigit() == true) return
                    remaining.trimStart()
                } else {
                    listOf(words, typed).filter { it.isNotBlank() }.joinToString("\n\n")
                }
                if (changed != typed) {
                    type(key, changed)
                    keepDrafts()
                }
            }
            "attached" -> attached[key] = event.rows("attached") + attached[key].orEmpty()
        }
    }
}
