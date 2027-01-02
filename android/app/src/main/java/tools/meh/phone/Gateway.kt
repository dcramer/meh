package tools.meh.phone

import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.text.format.DateFormat
import androidx.compose.runtime.*
import androidx.core.content.edit
import java.io.File
import java.util.TimeZone
import kotlinx.coroutines.*
import kotlinx.serialization.json.Json
import kotlinx.serialization.serializer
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
    return List(values.length()) { if (values.isNull(it)) "" else values.getString(it) }
}

internal val phoneJson = Json { ignoreUnknownKeys = true }

internal inline fun <reified T> JSONObject.typed(key: String): T = phoneJson.decodeFromString(get(key).toString())

internal inline fun <reified T : Any> JSONObject.typedOrNull(key: String): T? = if (isNull(key)) null else typed(key)

internal inline fun <reified T : Enum<T>> enumNamed(name: String): T? =
    enumValues<T>().getOrNull(serializer<T>().descriptor.getElementIndex(name))

internal inline fun <reified T : Enum<T>> T.sentAs(): String = serializer<T>().descriptor.getElementName(ordinal)

internal fun rowState(name: String): RowState? = enumNamed<RowState>(name)

private val noView = PhoneView(
    agentChoices = emptyList(),
    allQuiet = "",
    automationFindings = emptyList(),
    billingOptions = BillingOptions(keyNames = null, keys = emptyList(), oauthProviders = emptyList(), plans = emptyList()),
    canAdmin = false,
    canCreateSpace = false,
    canOperate = true,
    connectors = emptyList(),
    conversationView = ConversationView.Summary,
    devices = DeviceList(devices = emptyList(), isOld = false, says = ""),
    extensions = emptyList(),
    greeting = "",
    groups = emptyList(),
    history = null,
    illustration = "",
    last = null,
    manages = false,
    newNeedsProject = false,
    news = null,
    pageGroups = emptyList(),
    pages = emptyList(),
    pinnedArtifacts = emptyList(),
    profiles = emptyList(),
    projects = emptyList(),
    pushRelay = false,
    sections = emptyList(),
    settings = SettingsSummary(
        connectorsNeedsYou = false,
        devicesNeedsYou = false,
        extensionsNeedsYou = false,
        notifyFinished = true,
        profilesNeedsYou = false,
        searchConnectors = false,
        searchDevices = false,
        searchExtensions = false,
        searchProfiles = false,
        searchSkills = false,
        skillsNeedsYou = false,
        skillsSay = ""
    ),
    signIns = emptyList(),
    skillSources = emptyList(),
    synced = false,
    threads = emptyMap(),
    todos = emptyList(),
    unpinnedPagesUnread = null,
    artifactGlyphs = emptyList(),
    unread = emptyList(),
    updates = emptyList(),
    updating = null,
    waiting = emptyList(),
    words = emptyList(),
    workers = 0
)

data class SyncNote(val words: String, val isUpdating: Boolean)

class Gateway(val context: Context, intent: Intent) : Native.Listener {
    val scope = CoroutineScope(Dispatchers.Main + SupervisorJob())
    private val extras = if (BuildConfig.DEBUG) intent.extras else null
    val shot = extras?.getString("MehShot")
    private val look = extras?.getString("MehLook")
    val thread = extras?.getString("MehShotThread")
    val typed = extras?.getString("MehShotTyped")
    private val mock = extras?.getString("MehMock")?.takeIf { it.isNotEmpty() }
    private val testing = shot != null || mock != null
    val shotSay = if (testing) extras?.getString("MehShotSay") else null
    val shotTypes = if (testing) extras?.getString("MehShotTypes") else null
    val shotOpens = if (testing) extras?.getString("MehShotOpens")?.split('/') else null
    val shotPanel = if (testing) extras?.getString("MehShotPanel") else null
    private var shotTaps = if (testing) extras?.getString("MehShotTaps") else null
    val says = if (testing) extras?.getString("MehSays") else null
    var shotAnswered by mutableStateOf(false)
    private val preferences = context.getSharedPreferences(if (testing) "shots" else "phone", Context.MODE_PRIVATE)
    var theme by mutableStateOf(Theme.from(look ?: preferences.getString("theme", null)))
        private set

    fun chooseTheme(next: Theme) {
        theme = next
        preferences.edit { putString("theme", next.slug) }
    }

    var otherThreadsOpen by mutableStateOf(preferences.getBoolean("other_threads_open", false))
        private set

    fun chooseOtherThreadsOpen(open: Boolean) {
        otherThreadsOpen = open
        preferences.edit { putBoolean("other_threads_open", open) }
        ask("other_threads", "open" to open)
    }

    var foldedSections by mutableStateOf(preferences.getStringSet("folded_sections", null).orEmpty().toSet())
        private set

    fun foldSection(group: String, folded: Boolean) {
        foldedSections = if (folded) foldedSections + group else foldedSections - group
        preferences.edit { putStringSet("folded_sections", foldedSections) }
    }

    var lastProject: String
        get() = preferences.getString("lastProject", "").orEmpty()
        set(value) { preferences.edit { putString("lastProject", value) } }

    var isTyping by mutableStateOf(shotTypes != null || preferences.getString("composes", null) == "typing")
        private set

    fun compose(typing: Boolean) {
        isTyping = typing
        preferences.edit { putString("composes", if (typing) "typing" else "talking") }
    }

    var screens by mutableStateOf<JSONObject?>(null)
    var liveReady by mutableStateOf(false)
    var panelReady by mutableStateOf(false)
    var usage by mutableStateOf<JSONObject?>(null)
    var view by mutableStateOf(noView, referentialEqualityPolicy())
        private set
    val hasView get() = view !== noView
    val devices get() = view.devices
    var deviceLoad by mutableStateOf<DeviceLoad?>(null)
        private set
    var threadArtifacts by mutableStateOf<ThreadArtifactsSheet?>(null)
    var keyPage by mutableStateOf<JSONObject?>(null)
    private var servicePage by mutableStateOf<JSONObject?>(null)
    var signIn by mutableStateOf<JSONObject?>(null)
    var showsUsage by mutableStateOf<String?>(null)
    var callback by mutableStateOf<String?>(null)
    var agentSignIn by mutableStateOf<JSONObject?>(null)
    var providerSignIn by mutableStateOf<JSONObject?>(null)
    var you by mutableStateOf("")
    var isDemo by mutableStateOf(false)
        private set
    val mockShot = mock != null && shot != null
    val lock = PhoneLock(this)
    val speech = Speech(this)
    val notifications = Notifications(this)
    var standing by mutableStateOf<Standing?>(null)
        private set
    var shutOut by mutableStateOf<AccessRevoked?>(null)
        private set
    var gatewayEpoch by mutableIntStateOf(0)
        private set
    var pairingFromBlocked by mutableStateOf(false)
    var name by mutableStateOf("")
        private set
    var gatewayAddress by mutableStateOf<String?>(null)
        private set
    var lastHeardMs by mutableStateOf<Long?>(null)
        private set
    var outboxWaiting by mutableIntStateOf(0)
        private set
    var syncNote by mutableStateOf<SyncNote?>(null)
        private set
    var networkLabel by mutableStateOf("Online")
        private set
    val isNetworkSatisfied get() = networkLabel != "Offline"
    val trouble get() = when (val its = standing) {
        is Standing.Offline -> its.trouble
        is Standing.TooOld -> its.trouble
        null, Standing.Unpaired, Standing.Connecting, Standing.Online, is Standing.Suspended, is Standing.Removed -> null
    }
    val why get() = when (val its = standing) {
        is Standing.Offline -> its.why
        is Standing.Suspended -> its.why
        is Standing.Removed -> its.why
        is Standing.TooOld -> its.why
        null, Standing.Unpaired, Standing.Connecting, Standing.Online -> null
    }
    val isUpdating get() = (standing as? Standing.Offline)?.isUpdating == true
    val isBlocked get() = shutOut == AccessRevoked.Blocked
    val isRemoved get() = shutOut == AccessRevoked.Removed
    val isShutOut get() = shutOut != null
    val hasConnectionBox get() = !isShutOut && trouble != null
    val hasReachabilityIssue get() = when (standing) {
        is Standing.Offline, is Standing.Suspended, is Standing.TooOld -> true
        null, Standing.Unpaired, Standing.Connecting, Standing.Online, is Standing.Removed -> false
    }
    val canLookAgain get() = when (standing) {
        Standing.Connecting, Standing.Online, is Standing.Offline, is Standing.Suspended -> true
        null, Standing.Unpaired, is Standing.Removed, is Standing.TooOld -> false
    }
    val newNeedsProject get() = view.newNeedsProject
    val canOperate get() = view.canOperate
    val canAdmin get() = view.canAdmin
    val canCreateSpace get() = view.canCreateSpace
    var spaceForm by mutableStateOf<JSONObject?>(null)
        private set
    var permissionSheet by mutableStateOf<JSONObject?>(null)
        private set
    var start by mutableStateOf<JSONObject?>(null)
        private set
    var models by mutableStateOf(JSONObject())
        private set
    var skillsHeard by mutableIntStateOf(0)
        private set
    var found by mutableStateOf<SearchResults?>(null)
    var findsIn by mutableStateOf<String?>(null)
    var finding by mutableStateOf<JSONObject?>(null)
    var findStarts by mutableIntStateOf(0)
        private set
    var jumpsTo by mutableStateOf<String?>(null)
    var canDismiss by mutableStateOf(false)
        private set
    var startError by mutableStateOf<String?>(null)
        private set
    var toasts by mutableStateOf<List<ToastItem>>(emptyList())
        private set
    var coveringSheets by mutableIntStateOf(0)
    val announcedToasts = mutableSetOf<Long>()
    private var reportedToastsVisible: Boolean? = null
    var savings by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    val saves = mutableStateListOf<File>()
    var invited by mutableStateOf(extras?.getString("MehPair"))
    var goTo by mutableStateOf<String?>(null)
    var goToArtifact by mutableStateOf<Pair<String, String>?>(null)
    var typesIn by mutableStateOf<String?>(null)
    var wentOn by mutableStateOf<JSONObject?>(null)
    var startOver by mutableStateOf<String?>(null)
    var left by mutableStateOf<String?>(null)
    var panel by mutableStateOf<JSONObject?>(null)
    private var newIn by mutableStateOf<String?>(null)
    private var overview by mutableStateOf<JSONObject?>(null)
    private var subthreads by mutableStateOf<JSONObject?>(null)
    private var things by mutableStateOf<JSONObject?>(null)
    private var thing by mutableStateOf<JSONObject?>(null)
    val html = HtmlPageController(this)
    val artifact = ArtifactPageController(this)
    var old by mutableStateOf<JSONObject?>(null)
    var clicking by mutableStateOf<Where?>(null)
        private set
    private val steps = mutableStateMapOf<Int, JSONObject>()
    private val unfolded = mutableStateMapOf<String, JSONObject>()
    private var looking: Where? = null
    private var lookingId: Int? = null
    val pageWaiting = mutableStateMapOf<String, String>()
    val answered = mutableStateMapOf<String, Boolean>()
    val drafts = mutableStateMapOf<String, String>()
    val draftCursorAtStart = mutableStateMapOf<String, Int>()
    val attached = mutableStateMapOf<String, List<JSONObject>>()
    val pendingAttachments = mutableStateMapOf<String, List<PendingAttachment>>()
    val replyTo = mutableStateMapOf<String, ReplyTo>()
    val artifactOrigin = mutableStateMapOf<String, ArtifactOrigin>()
    var replyPickedFromPanel by mutableStateOf<String?>(null)
    private val pendingCancels = mutableMapOf<Long, () -> Unit>()
    private var nextPendingId = 0L
    var loaded by mutableStateOf(false)
    val runPages = mutableMapOf<String, (String) -> Unit>()
    val pageReloads = mutableStateMapOf<String, Int>()
    var pageAsked: ((JSONObject) -> Unit)? = null
    var glassMoved: (() -> Unit)? = null
    @Volatile var frame: ((Long, ByteArray, Boolean, Boolean, Int, Int) -> Unit)? = null
    private var pendingLink: Uri? = null
    internal val delivery = BackgroundDelivery(this, testing)
    private var saving: Job? = null
    private val unsaved = mutableSetOf<String>()
    private var draftsSet = 0L
    private val draftGenerations = mutableMapOf<String, Int>()
    private var asked = 0L
    private val replies = mutableMapOf<Long, CompletableDeferred<Any?>>()
    internal val phone: Long

    init {
        val home = File(context.noBackupFilesDir, if (testing) "shots" else "phone")
        phone = Native.start(context, home.absolutePath, this)
        if (phone == 0L) {
            lock.failed()
            standing = Standing.Unpaired
            startError = "This device couldn't connect."
        } else if (mock != null && shot != "pair") {
            demo(mock, instant = shot != null)
        }
        watchNetwork()
    }

    private fun watchNetwork() {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return
        val main = Handler(Looper.getMainLooper())
        var current = manager.activeNetwork
        var currentPath = manager.getNetworkCapabilities(current)
        val underlying = mutableMapOf<Network, NetworkCapabilities>()
        var hadInternet = false
        fun update(network: Network?, path: NetworkCapabilities?) {
            val label = when {
                path == null -> "Offline"
                path.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "Wi-Fi"
                path.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "Cellular"
                path.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "Ethernet"
                else -> "Online"
            }
            val hasInternet = path?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true
            val changed = current != network || networkLabel != label || hasInternet && !hadInternet
            current = network
            currentPath = path
            hadInternet = hasInternet
            networkLabel = label
            if (path != null && hasInternet) {
                speech.network(isNetworkMetered(path, underlying.values))
            }
            if (isNetworkSatisfied && changed && canLookAgain && delivery.awake) lookAgain()
        }
        update(current, currentPath)
        manager.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                update(network, capabilities)
            }

            override fun onLost(network: Network) {
                if (network == current) update(null, null)
            }
        }, main)
        val underlyingRequest = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()
        manager.registerNetworkCallback(underlyingRequest, object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                underlying[network] = capabilities
                if (currentPath?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true) {
                    update(current, currentPath)
                }
            }

            override fun onLost(network: Network) {
                if (underlying.remove(network) != null &&
                    currentPath?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
                ) {
                    update(current, currentPath)
                }
            }
        }, main)
    }

    fun lookAgain() = ask("look_again")

    suspend fun refresh() {
        try {
            request(json("ask" to "refresh"))
        } catch (_: IllegalStateException) {
        }
    }

    private fun demo(scenario: String, instant: Boolean = false) {
        isDemo = true
        keepDrafts()
        ask("mock", "scenario" to scenario, "instant" to instant)
    }

    suspend fun enterDemo(scenario: String) {
        keepDrafts()
        request(json("ask" to "mock", "scenario" to scenario, "instant" to false))
        isDemo = true
    }

    val needsYou get() = view.waiting.filter { it in view.threads }

    val allPages get() = view.pageGroups.flatMap { it.pages }

    fun pageFor(where: Where): SidebarPage? =
        allPages.firstOrNull { it.extensionId == where.page && it.page.orEmpty() == where.named }

    fun pinPage(extension: String, page: String?, pinned: Boolean) {
        if (page.isNullOrEmpty()) ask("pin_page", "extension" to extension, "pinned" to pinned)
        else ask("pin_page", "extension" to extension, "page" to page, "pinned" to pinned)
    }

    fun composeProject(project: String) {
        lastProject = project
        if (start?.str("project") != project) start = null
        ask("compose", "project" to project)
    }

    val last get() = view.last.takeIf { shot == null }

    fun signIn(to: String) = ask("sign_in", "to" to to)

    fun turnScope(device: String, scope: String, on: Boolean) =
        ask("turn_scope", "device" to device, "scope" to scope, "on" to on)

    fun renameDevice(device: String, name: String) =
        ask("rename_device", "device" to device, "name" to name)

    fun suspendDevice(device: String) = ask("suspend_device", "device" to device)

    fun resumeDevice(device: String) = ask("resume_device", "device" to device)

    fun removeDevice(device: String) = ask("remove_device", "device" to device)

    fun deviceAction(action: DeviceAction) = when (val command = action.command) {
        is DeviceCommand.Settle ->
            ask("settle_question", "device" to action.device, "question" to command.question)
        DeviceCommand.Suspend -> suspendDevice(action.device)
        DeviceCommand.Resume -> resumeDevice(action.device)
        DeviceCommand.Remove -> removeDevice(action.device)
    }

    fun openSpaceForm(promote: String? = null) {
        if (promote != null) ask("open_space_form", "promote" to promote)
        else ask("open_space_form")
    }

    fun updateSpaceForm(
        name: String? = null,
        device: String? = null,
        setGroup: Boolean = false,
        group: String? = null,
        toggleProject: String? = null
    ) {
        val pairs = mutableListOf<Pair<String, Any?>>()
        if (name != null) pairs.add("name" to name)
        if (device != null) pairs.add("device" to device)
        if (setGroup) pairs.add("group" to group)
        if (toggleProject != null) pairs.add("toggle_project" to toggleProject)
        ask("update_space_form", *pairs.toTypedArray())
    }

    fun closeSpaceForm() = ask("close_space_form")

    fun createSpace() = ask("create_space")

    fun closePermissionSheet() = ask("close_permission_sheet")

    fun togglePermissionSkill(id: String) = ask("toggle_permission_skill", "id" to id)

    fun approvePermissionSheet() = ask("approve_permission_sheet")

    fun declinePermissionSheet() = ask("decline_permission_sheet")

    fun retryPermissionSheet() = ask("retry_permission_sheet")

    fun submitConnectorKey(header: String, secret: String) =
        ask("submit_connector_key", "header" to header, "secret" to secret)

    fun startConnectSignIn() = ask("start_connect_sign_in")

    fun act(action: ServiceAction, owner: String) =
        ask("act_on_service", "owner" to owner, "act" to JSONObject(phoneJson.encodeToString(action)))

    fun lookAtService(owner: String?) {
        if (owner != servicePage?.str("owner")) servicePage = null
        ask("look_at_service", "owner" to (owner ?: JSONObject.NULL))
    }

    fun servicePage(owner: String) = servicePage?.takeIf { it.str("owner") == owner }

    fun setNotifyFinished(on: Boolean) = ask("notify_finished", "on" to on)

    suspend fun setSkill(source: String, skillId: String, on: Boolean, sum: String?) {
        val payload = json("ask" to "set_skill", "source" to source, "skill_id" to skillId, "on" to on)
        if (!sum.isNullOrEmpty()) payload.put("sum", sum)
        request(payload)
    }
    fun info(id: String): ThreadInfo? = view.threads[id]

    fun link(uri: Uri) {
        if (uri.scheme != "meh") return
        if (standing == null) {
            pendingLink = uri
            return
        }
        if (isBlocked) {
            if (uri.host == "pair") {
                invited = uri.toString()
                pairingFromBlocked = true
            }
            return
        }
        if (uri.host == "thread") {
            ask("open_link", "url" to uri.toString())
        } else if (standing == Standing.Unpaired || isRemoved) {
            when (uri.host) {
                "demo", "pair" -> invited = uri.toString()
            }
        } else {
            toast(
                "cant",
                "This phone is paired with ${name.ifEmpty { "a gateway" }} already.",
                "Unpair it in Settings first."
            )
        }
    }

    fun toast(kind: String, what: String, more: String? = null) {
        if (more != null) ask("toast", "kind" to kind, "what" to what, "more" to more)
        else ask("toast", "kind" to kind, "what" to what)
    }

    fun closeToast(id: Long) {
        toasts = toasts.filterNot { it.id == id }
        ask("close_toast", "toast" to id)
    }

    fun runToastAction(id: Long) {
        toasts = toasts.filterNot { it.id == id }
        ask("toast_action", "id" to id)
    }

    fun setToastsVisible(on: Boolean) {
        if (reportedToastsVisible == on) return
        reportedToastsVisible = on
        ask("toasts_visible", "on" to on, "frozen" to (shot != null))
    }

    fun front() {
        if (!delivery.present) raiseFence()
        delivery.front()
        ask("zone", "name" to TimeZone.getDefault().id, "is_24_hour" to DateFormat.is24HourFormat(context))
        notifications.sayIfAllowed()
        lock.front()
        speech.front()
    }

    fun pause() {
        lock.pause()
        keepDrafts()
        ask("in_back")
    }

    fun back() {
        if (!delivery.present) return
        lock.back()
        speech.back()
        ask("leaving")
        delivery.back()
    }

    val fence get() = Native.fence(phone)

    private fun raiseFence() {
        val port = Native.raiseFence(phone)
        if (runPages.isNotEmpty()) keepsBehind(port, context) {}
    }

    fun ask(type: String, vararg pairs: Pair<String, Any?>) = ask(json("ask" to type, *pairs))

    fun openPrompt(text: String, source: String?) {
        keepDrafts()
        ask("open_prompt", "text" to text, "source" to source, "attaching_new" to isArriving("new"))
    }

    fun ask(request: JSONObject) = Native.ask(phone, request.toString())

    fun glass(does: JSONObject): JSONObject? = Native.glass(phone, does.toString())?.let { JSONObject(it) }

    suspend fun request(request: JSONObject): Any? = withContext(Dispatchers.Main.immediate) {
        check(phone != 0L) { "This device couldn't connect." }
        val id = ++asked
        val reply = CompletableDeferred<Any?>()
        replies[id] = reply
        try {
            request.put("request_id", id)
            ask(request)
            reply.await()
        } finally {
            replies.remove(id)
        }
    }

    fun hasSomethingNew(thread: String) = newIn == thread

    fun overview(thread: String) = overview?.takeIf { it.str("thread") == thread }

    fun subthreads(thread: String) = subthreads?.takeIf { it.str("thread") == thread }

    fun things(thread: String) = things?.takeIf { it.str("thread") == thread }

    fun thing(thread: String, which: String) =
        thing?.takeIf { it.str("thread") == thread && it.str("thing") == which }

    fun taps(what: String): Boolean {
        val isIt = shotTaps == what
        if (isIt) shotTaps = null
        return isIt
    }

    fun look(step: Step) = steps[step.number]

    fun stays(from: Step, to: Step) {
        steps[from.number]?.let { steps[to.number] = it }
    }

    fun unfolded(at: String) = unfolded[at]

    fun looksAt(what: Looking, again: Boolean, reload: Boolean = false) {
        val where = what.currentPlace
        if (lookingId != what.id) {
            lookingId?.let(::looksAway)
            lookingId = what.id
        }
        looking = where
        steps.keys.retainAll(what.steps.map { it.number }.toSet())
        unfolded.keys.retainAll(what.steps.flatMap { it.onScreen }.toSet())
        val now = what.now
        val since = if (where == what.where) what.since else ""
        ask(where.asks(
            "look", "step" to now.number, "at" to now.at, "since" to since, "unfolded" to now.onScreen,
            "asked" to now.asked.ifEmpty { null }, "typed" to now.typed, "again" to again, "reload" to reload
        ))
    }

    fun looksAway(fromId: Int) {
        if (lookingId != fromId) return
        steps.clear()
        unfolded.clear()
        old = null
        clicking = null
        looking = null
        lookingId = null
        ask("look_away")
    }

    fun isEmpty(key: String) = drafts[key].isNullOrBlank() && attached[key].isNullOrEmpty()

    fun canSend(key: String) = if (speech.talks(key)) speech.talk?.sends == null else !isEmpty(key) && !isArriving(key)

    fun clicks(click: JSONObject, taken: () -> Unit, failed: ((String) -> Unit)? = null) {
        scope.launch {
            try {
                request(click)
                taken()
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                val why = error.message ?: "Action failed."
                if (failed != null) failed(why) else toast("failed", why)
            }
        }
    }

    suspend fun send(key: String, ask: JSONObject): Any? {
        check(!isArriving(key)) { "Still attaching a file. Try again in a moment." }
        keepDrafts()
        val files = attached[key].orEmpty().map { it.str("id") }
        return request(ask.put("text", drafts[key].orEmpty()).put("files", JSONArray(files)))
    }

    data class DraftVersion(val set: Long, val generation: Int)

    suspend fun attach(key: String, name: String, file: File, version: DraftVersion): String? {
        if (version.set != draftsSet || version.generation != (draftGenerations[key] ?: 0)) {
            file.delete()
            return null
        }
        return try {
            (request(json("ask" to "attach", "key" to key, "name" to name, "path" to file.path, "set" to version.set)) as? JSONObject)
                ?.str("id")
                ?.ifEmpty { null }
        } catch (error: Exception) {
            file.delete()
            throw error
        }
    }

    fun detach(key: String, file: JSONObject) = detach(key, file.str("id"))

    fun detach(key: String, fileId: String) {
        attached[key] = attached[key].orEmpty().filterNot { it.str("id") == fileId }
        ask("detach", "key" to key, "file" to fileId)
    }

    data class PendingAttachment(val id: Long, val name: String, val isMedia: Boolean, val progress: Int? = null)

    fun beginPending(key: String, items: List<Pair<String, Boolean>>): Pair<DraftVersion, List<PendingAttachment>> {
        val created = items.map { (name, isMedia) -> PendingAttachment(++nextPendingId, name, isMedia) }
        pendingAttachments[key] = pendingAttachments[key].orEmpty() + created
        return DraftVersion(draftsSet, draftGenerations[key] ?: 0) to created
    }

    fun isPending(key: String, id: Long) = pendingAttachments[key]?.any { it.id == id } == true

    fun setPendingCancel(key: String, id: Long, cancel: () -> Unit) {
        if (!isPending(key, id)) {
            cancel()
            return
        }
        pendingCancels[id] = cancel
    }

    fun updatePending(key: String, id: Long, name: String? = null, isMedia: Boolean? = null, progress: Int? = null) {
        val current = pendingAttachments[key] ?: return
        val index = current.indexOfFirst { it.id == id }
        if (index < 0) return
        val existing = current[index]
        val updated = existing.copy(
            name = name ?: existing.name,
            isMedia = isMedia ?: existing.isMedia,
            progress = progress ?: existing.progress
        )
        if (updated != existing) {
            pendingAttachments[key] = current.toMutableList().apply { set(index, updated) }
        }
    }

    fun finishPending(key: String, id: Long) {
        pendingCancels.remove(id)
        val remaining = pendingAttachments[key].orEmpty().filterNot { it.id == id }
        if (remaining.isEmpty()) pendingAttachments.remove(key) else pendingAttachments[key] = remaining
    }

    fun cancelPending(key: String, id: Long) {
        val remaining = pendingAttachments[key].orEmpty().filterNot { it.id == id }
        if (remaining.isEmpty()) pendingAttachments.remove(key) else pendingAttachments[key] = remaining
        pendingCancels.remove(id)?.invoke()
    }

    private fun cancelAllPending(key: String? = null) {
        if (key != null) {
            val removed = pendingAttachments.remove(key).orEmpty()
            for (item in removed) pendingCancels.remove(item.id)?.invoke()
            return
        }
        val cancels = pendingCancels.values.toList()
        pendingCancels.clear()
        pendingAttachments.clear()
        for (cancel in cancels) cancel()
    }

    internal fun isArriving(key: String) = !pendingAttachments[key].isNullOrEmpty()

    fun type(key: String, text: String) {
        drafts[key] = text
        unsaved.add(key)
        if (saving?.isActive == true) return
        saving = scope.launch {
            delay(400)
            keepDrafts()
        }
    }

    fun setGoal(thread: String) {
        val typed = drafts[thread].orEmpty().trim()
        val isCommand = typed.split(Regex("\\s"), limit = 2).first() == "/goal"
        val goal = if (isCommand) typed.removePrefix("/goal").trim() else typed
        type(thread, "/goal $goal")
        goTo = thread
        typesIn = thread
    }

    fun say(key: String, words: String) {
        val typed = drafts[key].orEmpty()
        type(key, if (typed.isBlank()) words else "$typed\n\n$words")
    }

    fun clearReply(key: String) {
        replyTo.remove(key)
        ask("clear_reply", "key" to key)
    }

    fun clearArtifactOrigin(key: String) {
        artifactOrigin.remove(key)
        ask("clear_artifact_origin", "key" to key)
    }

    fun jumpTo(thread: String, message: FoundMessage) {
        ask("jump_to", "thread" to thread, "seq" to message.seq, "words" to JSONArray(message.words))
    }

    fun startFind(thread: String) {
        if (findsIn != thread) finding = null
        findsIn = thread
        findStarts++
    }

    fun find(thread: String, words: String) {
        ask("find_words", "thread" to thread, "words" to words)
    }

    fun findNext(thread: String, older: Boolean) {
        ask("find_step", "thread" to thread, "older" to older)
    }

    fun endFind() {
        val thread = findsIn ?: return
        findsIn = null
        finding = null
        ask("find_words", "thread" to thread)
    }

    fun jumpToReply(thread: String) {
        ask("jump_to_reply", "thread" to thread)
    }

    fun keepDrafts() {
        saving?.cancel()
        for (key in unsaved) ask("draft", "key" to key, "text" to drafts[key].orEmpty(), "set" to draftsSet)
        unsaved.clear()
    }

    override fun see(watching: Long, bytes: ByteArray, isVideo: Boolean, isWhole: Boolean, width: Int, height: Int) {
        frame?.invoke(watching, bytes, isVideo, isWhole, width, height)
    }

    override fun hear(json: String) {
        val event = JSONObject(json)
        val view = if (event.str("heard") == "view") phoneJson.decodeFromString<PhoneView>(json) else null
        scope.launch {
            view?.let { this@Gateway.view = it }
            heard(event, json)
        }
    }

    private fun heard(event: JSONObject, json: String) {
        val key = event.str("key")
        val thread = event.str("thread")
        when (event.str("heard")) {
            "standing" -> {
                val previous = standing
                val status = phoneJson.decodeFromString<GatewayStatus>(json)
                standing = status.standing
                if (status.accessRevoked != shutOut) {
                    shutOut = status.accessRevoked
                    if (shutOut != AccessRevoked.Blocked) pairingFromBlocked = false
                    if (shutOut != null) {
                        notifications.clear()
                        toasts = emptyList()
                    }
                }
                you = status.you.orEmpty()
                name = status.gateway.orEmpty()
                gatewayAddress = status.address
                outboxWaiting = status.outboxWaiting.toInt()
                status.lastHeardMs?.let { lastHeardMs = it }
                if (standing == Standing.Unpaired || isRemoved) {
                    gatewayAddress = null
                    outboxWaiting = 0
                    if (previous != null) {
                        isDemo = false
                    }
                }
                if (standing == Standing.Unpaired) {
                    clearGatewayState()
                }
                delivery.standing()
                pendingLink?.let { pendingLink = null; link(it) }
            }
            "sync_note" -> syncNote = if (event.isNull("words")) null else SyncNote(event.str("words"), event.bool("is_updating"))
            "left_gateway" -> {
                clearGatewayState()
                ProjectIcons.clear()
                foldedSections = emptySet()
                otherThreadsOpen = false
                preferences.edit {
                    remove("lastProject")
                    remove("folded_sections")
                    remove("other_threads_open")
                }
                java.io.File(context.cacheDir, "copies").deleteRecursively()
                java.io.File(context.cacheDir, "camera").deleteRecursively()
                gatewayEpoch++
            }
            "view" -> notifications.refresh()
            "lock" -> lock.hear(event)
            "alert" -> notifications.alert(event)
            "speech_model" -> speech.hearChoice(event)
            "speech" -> speech.hear(event)
            "usage" -> usage = event
            "device_load" -> deviceLoad = phoneJson.decodeFromString<DeviceLoad>(json)
            "key" -> keyPage = event
            "service" -> servicePage = event
            "screens" -> screens = event
            "glass" -> glassMoved?.invoke()
            "sign_in" -> signIn = event
            "sign_in_page" -> if (!event.isNull("url")) {
                pageAsked?.invoke(json("heard" to "open_link", "url" to event.str("url")))
            }
            "sign_in_alert" -> notifications.alertToSignIn(event)
            "device_alert" -> notifications.alertAboutDevice(event)
            "chatgpt_callback" -> callback = event.str("back")
            "agent_sign_in" -> agentSignIn = event
            "provider_sign_in" -> providerSignIn = event
            "start" -> start = event
            "space_form" -> spaceForm = event.obj("form")
            "permission_sheet" -> permissionSheet = event.obj("sheet")
            "models" -> {
                val menus = event.rows("menus")
                val threads = event.obj("threads") ?: return
                models = JSONObject().apply {
                    for (id in threads.keys()) put(id, menus.getOrNull(threads.getInt(id)))
                }
            }
            "skills" -> skillsHeard++
            "drawings" -> Drawings.hear(event)
            "project_icons" -> ProjectIcons.hear(event)
            "page" -> runPages[event.str("of")]?.invoke(event.str("js"))
            "reload_page" -> {
                val of = event.str("of")
                when (of) {
                    HTML -> html.handle(event)
                    ARTIFACT -> artifact.handle(event)
                    else -> pageReloads[of] = (pageReloads[of] ?: 0) + 1
                }
            }
            "waiting" -> pageWaiting[thread] = event.str("waiting")
            "can_dismiss" -> canDismiss = event.bool("on")
            "reply" -> {
                val reply = replies[event.optLong("id")]
                if (!event.isNull("error")) {
                    reply?.completeExceptionally(IllegalStateException(event.str("error")))
                } else {
                    reply?.complete(event.opt("ok").takeUnless { it == JSONObject.NULL })
                }
            }
            "open_link", "copy" -> pageAsked?.invoke(event)
            "savings" -> savings = event.rows("savings")
            "save" -> saves.add(File(event.str("path")))
            "go" -> goTo = thread
            "go_artifact" -> {
                val id = event.str("artifact")
                if (id.isNotEmpty()) {
                    goToArtifact = id to event.str("name").ifEmpty { "Artifact" }
                }
            }
            "went_on" -> wentOn = event
            "start_over" -> startOver = event.str("project")
            "left" -> left = event.str("project")
            "found" -> found = phoneJson.decodeFromString<SearchResults>(json)
            "thread_artifacts" -> threadArtifacts = phoneJson.decodeFromString<ThreadArtifactsSheet>(json)
            "thread_artifacts_closed" -> threadArtifacts = null
            "finding" -> if (thread == findsIn) finding = event.obj("finding")
            "open_panel" -> panel = event
            "something_new" -> newIn = thread.takeIf { event.bool("on") }
            "overview" -> overview = event
            "subthreads" -> subthreads = event
            "things" -> things = event
            "thing" -> thing = event
            "look" -> if (looking == Where.of(event)) {
                if (event.isNull("step")) unfolded[event.str("at")] = event else steps[event.getInt("step")] = event
            }
            "looks_are_old" -> if (looking == Where.of(event)) old = event
            "clicking" -> clicking = Where.of(event).takeIf { event.bool("on") }
            "copy_text" -> {
                val text = event.str("text")
                if (text.isNotEmpty()) {
                    val clipboard = context.getSystemService(android.content.ClipboardManager::class.java)
                    clipboard?.setPrimaryClip(android.content.ClipData.newPlainText("Copied", text))
                }
            }
            "open_html_step", "open_thread_from_html", "open_prompt_from_html", "confirm_html_action" -> html.handle(event)
            "artifact", "artifact_source", "recreate_artifact_web", "snapshot_artifact", "confirm_artifact_action" -> artifact.handle(event)
            "artifact_origin" -> {
                val originObj = event.optJSONObject("artifact_origin")
                val id = originObj?.str("artifact").orEmpty()
                val name = originObj?.str("name").orEmpty()
                if (id.isNotEmpty()) {
                    artifactOrigin[key] = ArtifactOrigin(id, name)
                    if (event.bool("from_panel")) {
                        typesIn = key
                        replyPickedFromPanel = key
                    }
                } else {
                    artifactOrigin.remove(key)
                }
            }
            "answered" -> answered[thread] = true
            "toasts" -> toasts = event.rows("toasts").map(ToastItem::from)
            "drafts" -> {
                val saved = event.obj("drafts") ?: return
                cancelAllPending()
                draftsSet = event.getLong("set")
                draftGenerations.clear()
                old = null
        clicking = null
        looking = null
        lookingId = null
        steps.clear()
        unfolded.clear()
        draftCursorAtStart.clear()
                saving?.cancel()
                unsaved.clear()
                drafts.clear()
                for (id in saved.keys()) drafts[id] = saved.str(id)
                val files = event.obj("attached") ?: return
                attached.clear()
                for (id in files.keys()) attached[id] = files.rows(id)
                replyTo.clear()
                val replies = event.obj("reply_to")
                if (replies != null) {
                    for (id in replies.keys()) {
                        ReplyTo.from(replies.optJSONObject(id))?.let { replyTo[id] = it }
                    }
                }
                artifactOrigin.clear()
                val origins = event.obj("artifact_origin")
                if (origins != null) {
                    for (id in origins.keys()) {
                        val originObj = origins.optJSONObject(id)
                        val artId = originObj?.str("artifact").orEmpty()
                        val artName = originObj?.str("name").orEmpty()
                        if (artId.isNotEmpty()) {
                            artifactOrigin[id] = ArtifactOrigin(artId, artName)
                        }
                    }
                }
            }
            "replace_draft" -> {
                cancelAllPending(key)
                drafts[key] = event.str("text")
                unsaved.remove(key)
                draftGenerations[key] = (draftGenerations[key] ?: 0) + 1
                if (event.bool("focus")) {
                    draftCursorAtStart.remove(key)
                    typesIn = key
                } else {
                    draftCursorAtStart[key] = (draftCursorAtStart[key] ?: 0) + 1
                }
                if (unsaved.isEmpty()) saving?.cancel()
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
            "attached" -> attached[key] = event.rows("attached")
            "reply_to" -> {
                val next = ReplyTo.from(event.optJSONObject("reply_to"))
                if (next != null) {
                    replyTo[key] = next
                    typesIn = key
                    if (event.bool("from_panel")) {
                        replyPickedFromPanel = key
                    }
                } else {
                    replyTo.remove(key)
                }
            }
        }
    }

    private fun clearGatewayState() {
        lastHeardMs = null
        notifications.clear()
        toasts = emptyList()
        savings = emptyList()
        saves.clear()
        announcedToasts.clear()
        speech.cancel()
        usage = null
        showsUsage = null
        view = noView
        deviceLoad = null
        threadArtifacts = null
        keyPage = null
        servicePage = null
        signIn = null
        callback = null
        agentSignIn = null
        providerSignIn = null
        screens = null
        spaceForm = null
        permissionSheet = null
        start = null
        models = JSONObject()
        syncNote = null
        pageWaiting.clear()
        answered.clear()
        found = null
        panel = null
        newIn = null
        overview = null
        subthreads = null
        things = null
        thing = null
        html.openPrompt = null
        artifact.disconnect()
        artifactOrigin.clear()
        old = null
        clicking = null
        looking = null
        lookingId = null
        steps.clear()
        unfolded.clear()
        draftCursorAtStart.clear()
        drafts.clear()
        attached.clear()
        cancelAllPending()
        replyTo.clear()
    }
}

data class ReplyTo(
    val icon: String?,
    val title: String,
    val detail: String?,
    val snippet: String,
    val isOpenOnly: Boolean,
    val hasSnapshot: Boolean,
    val snapshotPath: String?,
    val canJump: Boolean
) {
    val accessibleLabel: String
        get() {
            val parts = buildList {
                if (icon != null) add(title)
                if (detail != null) add(detail)
                if (snippet.isNotEmpty()) add(snippet)
            }
            val body = parts.joinToString(", ")
            return if (body.isEmpty()) title else "Replying to $body"
        }

    companion object {
        fun from(obj: JSONObject?): ReplyTo? {
            if (obj == null) return null
            val title = obj.str("title")
            if (title.isEmpty()) return null
            return ReplyTo(
                icon = obj.str("icon").ifEmpty { null },
                title = title,
                detail = obj.str("detail").ifEmpty { null },
                snippet = obj.str("snippet"),
                isOpenOnly = obj.bool("is_open_only"),
                hasSnapshot = obj.bool("has_snapshot"),
                snapshotPath = obj.str("snapshot_path").ifEmpty { null },
                canJump = obj.optBoolean("can_jump", true)
            )
        }
    }
}

internal fun isNetworkMetered(
    path: NetworkCapabilities,
    underlying: Collection<NetworkCapabilities>,
): Boolean {
    if (path.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) return false
    if (!path.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return true
    if (path.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) return true
    val hasWifi = path.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
    val hasEthernet = path.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
    return underlying.none { caps ->
        caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) &&
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) &&
            when {
                hasWifi || hasEthernet ->
                    (hasWifi && caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) ||
                        (hasEthernet && caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
                else -> true
            }
    }
}
