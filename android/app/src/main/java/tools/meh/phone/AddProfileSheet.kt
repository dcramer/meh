package tools.meh.phone

import android.content.ClipData
import android.content.ClipboardManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import java.util.UUID
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import org.json.JSONObject

internal enum class SignInStep { Choose, Installing, Checking, Agent, ChatGpt, Keys, Key, Provider, ProviderOAuth, Models, Cloud }

internal class ProfileSessions : ViewModel() {
    private val sessions = mutableMapOf<String, SignIn>()

    internal fun session(id: String, gateway: Gateway, existing: JSONObject?, device: String?, habitat: String?) =
        sessions.getOrPut(id) { SignIn(gateway, existing, device, habitat, viewModelScope) }

    fun close(id: String) {
        sessions.remove(id)?.choose()
    }
}

internal class SignIn(
    val gateway: Gateway,
    val existing: JSONObject?,
    initialDevice: String?,
    private val habitat: String?,
    private val scope: CoroutineScope
) {
    private var active: Job? = null
    var added by mutableStateOf<String?>(null)
    val agents get() = gateway.state.rows("agent_choices")
    val workers get() = gateway.onlineWorkers
    var deviceId by mutableStateOf(initialDevice ?: workers.firstOrNull()?.str("id").orEmpty())
    val ways get() = gateway.state.optJSONObject("ways_to_pay") ?: JSONObject()
    var harness by mutableStateOf(existing?.str("harness").orEmpty())
    private var picked by mutableStateOf(existing?.str("provider")?.ifEmpty { null })
    var pickedOAuth by mutableStateOf<JSONObject?>(null)
    var providerOAuthStarted by mutableStateOf(false)
    val from get() = ways.rows("keys").find { if (picked == null) it.str("harness") == harness else it.str("id") == picked }
    var addedKey by mutableStateOf<String?>(null)
    val newProfile get() = addedKey?.let { id -> gateway.state.rows("profiles").find { id in it.strings("same") } }
    var group by mutableStateOf(existing?.str("group").orEmpty())
    var method by mutableStateOf(existing?.str("sign_in_method").orEmpty())
    var step by mutableStateOf(SignInStep.Choose)
    var reply by mutableStateOf(JSONObject())
    var busy by mutableStateOf(false)
    var trouble by mutableStateOf<String?>(null)
    val device get() = workers.find { it.str("id") == deviceId }
    val agent get() = agents.find { it.str("harness") == harness }
    val agentStage get() = gateway.agentSignIn?.str("stage") ?: "starting"
    private val installing get() = "Installing ${agent?.str("name") ?: "agent"}"
    val title get() = when (step) {
        SignInStep.Choose -> if (existing == null) "Add profile" else "Sign in to ${existing.str("name")}"
        SignInStep.Installing -> installing
        SignInStep.Checking -> "Checking sign-in"
        SignInStep.Agent -> if (agentStage == "installing") installing else "Sign in on ${device?.str("name") ?: "device"}"
        SignInStep.ChatGpt -> "Sign in to ChatGPT"
        SignInStep.Keys -> "Add an API key"
        SignInStep.Key, SignInStep.Provider ->
            if (existing == null) from?.str("title").orEmpty() else "Replace the key of ${existing.str("name")}"
        SignInStep.ProviderOAuth ->
            "Sign in to ${pickedOAuth?.str("name") ?: existing?.str("name") ?: "provider"}"
        SignInStep.Models -> ""
        SignInStep.Cloud -> "Use a Google Cloud project"
    }

    fun choose() {
        active?.cancel()
        active = null
        if (providerOAuthStarted) {
            providerOAuthStarted = false
            gateway.ask("end_provider_sign_in")
        }
        pickedOAuth = null
        step = SignInStep.Choose
        method = ""
        trouble = null
        reply = JSONObject()
    }

    fun back() = if (step == SignInStep.Provider || step == SignInStep.Key && picked != null) pickKey() else choose()

    fun pickKey() {
        choose()
        picked = null
        step = SignInStep.Keys
    }

    fun pick(way: JSONObject) {
        picked = null
        harness = way.str("harness")
        method = way.str("by")
    }

    fun pickOAuthProvider(provider: JSONObject) {
        trouble = null
        pickedOAuth = provider
        providerOAuthStarted = false
        step = SignInStep.ProviderOAuth
    }

    fun pickFrom(key: JSONObject) {
        trouble = null
        picked = key.str("id")
        if (key.isNull("harness")) {
            step = SignInStep.Provider
            return
        }
        harness = key.str("harness")
        method = "key"
    }

    suspend fun attempt(block: suspend () -> Unit) {
        trouble = null
        try {
            block()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            if (step == SignInStep.Installing || step == SignInStep.Checking) choose()
            trouble = error.message ?: "Couldn't sign in."
        }
    }

    fun startOnce() {
        if (active == null && method.isNotEmpty()) {
            active = scope.launch(start = CoroutineStart.LAZY) { attempt { start() } }
            active?.start()
        }
    }

    private suspend fun start() {
        if (method == "provider_oauth") {
            step = SignInStep.ProviderOAuth
            startProviderOAuth(null, emptySet())
            return
        }
        if (method == "provider") {
            step = SignInStep.Provider
            return
        }
        val selected = device
        if (selected == null) {
            choose()
            trouble = "None of your devices are online."
            return
        }
        if (method != "subscription" && harness !in selected.strings("agents")) {
            step = SignInStep.Installing
            if (harness !in selected.strings("installing_agents")) {
                gateway.request(json("ask" to "install_agent", "device" to deviceId, "harness" to harness))
            }
            var installing = harness in selected.strings("installing_agents")
            snapshotFlow { device }.first { current ->
                if (current == null || harness in current.strings("agents")) return@first true
                val running = harness in current.strings("installing_agents")
                check(!installing || running) { "Couldn't install ${agent?.str("name") ?: "the agent"}." }
                installing = running
                false
            }
            check(device != null) { "${selected.str("name")} is offline." }
        }
        when (method) {
            "subscription" -> subscription()
            "plan" -> {
                gateway.callback = null
                step = SignInStep.Checking
                reply = gateway.request(json("ask" to "start_chat_gpt_sign_in", "profile" to existing?.str("id"))) as JSONObject
                step = SignInStep.ChatGpt
            }
            "key" -> step = SignInStep.Key
            "cloud" -> step = SignInStep.Cloud
        }
    }

    suspend fun submit(kind: String, vararg values: Pair<String, Any?>) {
        val asked = json("ask" to kind, "profile" to existing?.str("id"), "group" to group.ifBlank { null }, *values)
        val result = gateway.request(asked) as JSONObject
        added = result.getString("profile")
    }

    fun launchProviderOAuth(name: String?, agents: Set<String>) {
        active?.cancel()
        active = scope.launch { attempt { startProviderOAuth(name, agents) } }
    }

    private suspend fun startProviderOAuth(name: String?, agents: Set<String>) {
        val provider = existing?.str("provider") ?: pickedOAuth?.str("id") ?: return
        gateway.providerSignIn = null
        trouble = null
        providerOAuthStarted = true
        var isOver = false
        try {
            val asked = json(
                "ask" to "start_provider_sign_in",
                "provider" to provider,
                "profile" to existing?.str("id"),
                "key" to existing?.str("key")?.ifEmpty { null },
                "group" to group.ifBlank { null },
                "name" to if (existing == null) name?.trim()?.ifEmpty { null } else null,
                "agents" to if (existing == null) agents else emptySet<String>(),
            )
            gateway.request(asked)
            val ended = snapshotFlow { gateway.providerSignIn }.filterNotNull().first { its ->
                its.str("stage") == "done" || its.str("stage") == "failed"
            }
            isOver = true
            providerOAuthStarted = false
            check(ended.str("stage") == "done") { ended.str("why") }
            val profile = ended.str("profile")
            if (existing != null) {
                added = profile
            } else {
                addedKey = profile
                step = SignInStep.Models
            }
        } finally {
            providerOAuthStarted = false
            if (!isOver) gateway.ask("end_provider_sign_in")
        }
    }

    suspend fun submitProvider(key: String, name: String, agents: Set<String>) {
        val asked = json(
            "ask" to "add_provider_profile", "provider" to (existing?.str("provider") ?: from?.str("id")),
            "key" to key.trim(), "name" to name.trim().ifEmpty { null }, "agents" to agents,
            "profile" to existing?.str("id"), "group" to group.ifBlank { null }
        )
        val profile = (gateway.request(asked) as JSONObject).getString("profile")
        if (existing != null) {
            added = profile
            return
        }
        addedKey = profile
        step = SignInStep.Models
    }

    suspend fun send(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        try {
            attempt(block)
        } finally {
            busy = false
        }
    }

    suspend fun finishPlan(back: String) {
        if (back.isBlank() || step != SignInStep.ChatGpt) return
        step = SignInStep.Checking
        submit("finish_chat_gpt_sign_in", "device" to deviceId, "back" to back.trim())
    }

    suspend fun finishProviderOAuth(back: String) {
        gateway.request(json("ask" to "finish_provider_sign_in", "back" to back.trim()))
    }

    suspend fun sendCode(code: String) {
        gateway.request(json("ask" to "send_agent_sign_in_code", "code" to code.trim()))
    }

    private suspend fun subscription() {
        gateway.agentSignIn = null
        step = SignInStep.Checking
        var isOver = false
        try {
            gateway.request(json(
                "ask" to "start_agent_sign_in", "device" to deviceId, "harness" to harness,
                "profile" to existing?.str("id"), "group" to group.ifBlank { null }, "habitat" to habitat
            ))
            step = SignInStep.Agent
            val ended = snapshotFlow { gateway.agentSignIn }.filterNotNull().first { its ->
                if (its.str("stage") == "open") trouble = its.str("refused").ifEmpty { null }
                its.str("stage") == "done" || its.str("stage") == "failed"
            }
            isOver = true
            step = SignInStep.Checking
            check(ended.str("stage") == "done") { ended.str("why") }
            added = ended.str("profile")
        } finally {
            if (!isOver) gateway.ask("end_agent_sign_in")
        }
    }
}

@Composable
fun AddProfileSheet(
    gateway: Gateway,
    existing: JSONObject? = null,
    initialDevice: String? = null,
    dismiss: () -> Unit,
    done: (String) -> Unit = {},
    habitat: String? = null
) {
    val look = LocalLook.current
    val activity = LocalActivity.current as ComponentActivity
    val sessions = remember(activity) { ViewModelProvider(activity)[ProfileSessions::class.java] }
    val id = rememberSaveable(gateway.you, existing?.str("id"), initialDevice) { UUID.randomUUID().toString() }
    val signIn = remember(id) { sessions.session(id, gateway, existing, initialDevice, habitat) }
    DisposableEffect(id) {
        onDispose {
            if (!activity.isChangingConfigurations && !gateway.lock.covered) {
                if (signIn.step == SignInStep.Models && signIn.added == null) {
                    gateway.ask("look_at_key", "key" to JSONObject.NULL)
                }
                sessions.close(id)
            }
        }
    }
    LaunchedEffect(signIn.added) {
        signIn.added?.let {
            dismiss()
            done(it)
        }
    }
    val scope = rememberCoroutineScope()
    val cancel = signIn.step == SignInStep.Choose || existing != null
    LaunchedEffect(signIn, signIn.method) { signIn.startOnce() }
    LaunchedEffect(signIn, gateway.callback, signIn.step, gateway.lock.active) {
        val back = gateway.callback ?: return@LaunchedEffect
        if (signIn.step == SignInStep.ChatGpt && gateway.lock.active) {
            gateway.callback = null
            scope.launch { signIn.attempt { signIn.finishPlan(back) } }
        }
    }
    Sheet(dismiss, large = true) {
        if (signIn.step == SignInStep.Models) {
            val profile = signIn.newProfile
            if (profile == null) Box(Modifier.padding(16.dp)) { Waiting("Getting its models") }
            else ModelsPage(gateway, profile.str("key"), profile.str("name")) { signIn.added = profile.str("id") }
            return@Sheet
        }
        Row(Modifier.fillMaxWidth().height(Size.bar.grown), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.width(80.dp).height(Size.row).press {
                if (cancel) dismiss() else signIn.back()
            }, Alignment.Center) {
                Text(if (cancel) "Cancel" else "Back", style = Type.control, color = look.text)
            }
            Text(
                signIn.title, Modifier.weight(1f).semantics { heading() }, style = Type.barTitle, color = look.text,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center
            )
            Spacer(Modifier.width(80.dp))
        }
        Column(
            Modifier.align(Alignment.CenterHorizontally).widthIn(max = 440.dp).fillMaxWidth()
                .fillMaxHeight(0.9f).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp)
        ) {
            signIn.trouble?.let { FailedLine(it) }
            when (signIn.step) {
                SignInStep.Choose -> ChooseSignIn(signIn) { account ->
                    signIn.step = SignInStep.Checking
                    scope.launch {
                        signIn.attempt {
                            signIn.submit("add_found_profile", "harness" to account.str("harness"), "account" to account.getJSONObject("account"))
                        }
                    }
                }
                SignInStep.Installing -> Installing(signIn)
                SignInStep.Checking -> Waiting("Checking who's signed in…")
                SignInStep.Agent -> AgentSignIn(signIn)
                SignInStep.ChatGpt -> BrowserSignIn(signIn, "ChatGPT", signIn.reply.str("url")) { back ->
                    scope.launch { signIn.attempt { signIn.finishPlan(back) } }
                }
                SignInStep.Keys -> SettingsGroup {
                    for (key in signIn.ways.rows("keys")) {
                        Setting(key.str("name"), key.str("says"), leading = { Icon(key.str("icon"), color = look.code) }) {
                            signIn.pickFrom(key)
                        }
                    }
                }
                SignInStep.Key -> KeySignIn(signIn)
                SignInStep.Provider -> ProviderKey(signIn)
                SignInStep.ProviderOAuth -> ProviderOAuthSignIn(signIn)
                SignInStep.Models -> Unit
                SignInStep.Cloud -> CloudSignIn(signIn)
            }
        }
    }
}

@Composable
private fun ChooseSignIn(signIn: SignIn, foundAccount: (JSONObject) -> Unit) {
    val look = LocalLook.current
    val workers = signIn.workers
    val current = signIn.device ?: workers.firstOrNull()
    if (current == null) {
        Text("None of your devices are online, so there's nowhere to sign in.", style = Type.reading, color = look.quiet)
        return
    }
    val selected = current.str("id")
    var accounts by remember(selected) { mutableStateOf(emptyList<JSONObject>()) }
    LaunchedEffect(selected) {
        signIn.deviceId = selected
        if (signIn.existing == null && !signIn.gateway.isDemo) {
            try {
                val reply = signIn.gateway.request(json("ask" to "get_accounts", "device" to selected)) as JSONObject
                accounts = reply.rows("accounts")
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                signIn.trouble = error.message
            }
        }
    }
    RowGroup("Device") {
        Panel {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(current.str("icon"))
                Text(current.str("name"), Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                if (workers.size > 1) {
                    MenuButton("Switch") { close ->
                        for (device in workers) {
                            MenuChoice(device.str("name"), isOn = selected == device.str("id")) {
                                close()
                                signIn.deviceId = device.str("id")
                            }
                        }
                    }
                }
            }
        }
    }
    RowGroup("Plan or key") {
        for (found in accounts) {
            Setting(found.str("name"), found.str("detail"), leading = { Icon(found.str("icon"), color = look.code) }) {
                foundAccount(found)
            }
        }
        val existing = signIn.existing
        val plans = signIn.ways.rows("plans").filter { existing == null || it.str("harness") == existing.str("harness") }
        val itsMakers = existing?.let { its -> signIn.ways.rows("keys").find { it.str("harness") == its.str("harness") } }
        for (way in plans) {
            Setting(way.str("name"), way.str("detail"), leading = { Icon(way.str("icon"), color = look.code) }) {
                signIn.pick(way)
            }
        }
        if (existing == null) {
            for (provider in signIn.ways.rows("oauth_providers")) {
                Setting(provider.str("name"), "Sign in in your browser", leading = { Icon(provider.str("icon"), color = look.code) }) {
                    signIn.pickOAuthProvider(provider)
                }
            }
        }
        if (itsMakers != null) {
            Setting("API key", itsMakers.str("name"), leading = { Icon("key", color = look.code) }) {
                signIn.pickFrom(itsMakers)
            }
        } else if (existing == null && !signIn.ways.isNull("whose_keys")) {
            Setting("API key", signIn.ways.str("whose_keys"), leading = { Icon("key", color = look.code) }) { signIn.pickKey() }
        }
    }
    if (signIn.gateway.state.strings("groups").isNotEmpty()) {
        GroupPicker(signIn.gateway, signIn.group) { signIn.group = it.orEmpty() }
    }
}

@Composable
internal fun Waiting(words: String) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        CircularProgressIndicator(Modifier.size(Size.icon), color = look.quiet, trackColor = Color.Transparent, strokeWidth = 2.dp)
        Text(words, style = Type.control, color = look.quiet)
    }
}

@Composable
private fun OpenSignIn(gateway: Gateway, site: String, url: String) {
    SubmitButton("Open $site sign-in page") { gateway.ask("open_link", "url" to url) }
}

@Composable
private fun Installing(signIn: SignIn) = Waiting(
    "Installing ${signIn.agent?.str("name")} on ${signIn.device?.str("name")}. This can take a minute."
)

@Composable
private fun AgentSignIn(signIn: SignIn) {
    val look = LocalLook.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val site = signIn.agent?.str("site_name") ?: "the provider"
    val deviceCode = signIn.gateway.agentSignIn?.str("code").orEmpty()
    val url = signIn.gateway.agentSignIn?.str("url").orEmpty()
    when (signIn.agentStage) {
        "installing" -> Installing(signIn)
        "starting" -> Waiting("Getting the page to sign in on…")
        "open" -> if (deviceCode.isNotEmpty()) {
            Text("Sign in on $site's page in your browser, and enter this code there.", style = Type.reading, color = look.quiet)
            SettingsGroup {
                Panel {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        SelectionContainer(Modifier.weight(1f)) {
                            Text(deviceCode, style = Type.mono(Size.title, FontWeight.SemiBold), letterSpacing = 3.sp, color = look.text)
                        }
                        PlainButton("Copy code") {
                            context.getSystemService(ClipboardManager::class.java)
                                ?.setPrimaryClip(ClipData.newPlainText("meh", deviceCode))
                        }
                    }
                }
            }
            OpenSignIn(signIn.gateway, site, url)
            Waiting("Waiting for you to finish there…")
        } else {
            var code by remember { mutableStateOf("") }
            Text(
                "Sign in on $site's page in your browser, then paste the code or callback URL back here.",
                style = Type.reading, color = look.quiet
            )
            OpenSignIn(signIn.gateway, site, url)
            ProfileField("Code or callback URL", "Paste code or URL", code) { code = it }
            SubmitButton(if (signIn.busy) "Sending" else "Continue", code.isNotBlank() && !signIn.busy) {
                scope.launch { signIn.send { signIn.sendCode(code) } }
            }
        }
        "checking" -> Waiting("Checking the code…")
        else -> Waiting("Finishing sign-in…")
    }
}

@Composable
private fun BrowserSignIn(signIn: SignIn, site: String, url: String, submit: (String) -> Unit) {
    var back by remember(url) { mutableStateOf("") }
    Text(
        "Sign in on $site's page in your browser. If it doesn't hand you back automatically, paste the final page address below.",
        style = Type.reading, color = LocalLook.current.quiet
    )
    OpenSignIn(signIn.gateway, site, url)
    ProfileField("Callback URL", "http://127.0.0.1:…", back) { back = it }
    SubmitButton(if (signIn.busy) "Checking" else "Continue", back.isNotBlank() && !signIn.busy) { submit(back) }
}

@Composable
private fun KeySignIn(signIn: SignIn) {
    val scope = rememberCoroutineScope()
    var key by remember { mutableStateOf("") }
    ProfileField("API key", signIn.from?.str("starts").orEmpty(), key, secret = true) { key = it }
    Text(
        "Your gateway keeps it for all your devices. It can't be read back.",
        style = Type.note, color = LocalLook.current.quiet
    )
    val button = if (signIn.existing == null) "Add" else "Replace key"
    SubmitButton(if (signIn.busy) "Checking it" else button, key.isNotBlank() && !signIn.busy) {
        scope.launch {
            signIn.send {
                signIn.submit("add_key_profile", "device" to signIn.deviceId, "harness" to signIn.harness, "key" to key.trim())
            }
        }
    }
}

@Composable
private fun ProviderKey(signIn: SignIn) {
    val look = LocalLook.current
    val scope = rememberCoroutineScope()
    val from = signIn.from.takeIf { signIn.existing == null }
    val all = from?.rows("agents").orEmpty()
    var name by remember { mutableStateOf("") }
    var key by remember { mutableStateOf("") }
    var agents by remember { mutableStateOf(all.map { it.str("harness") }.toSet()) }
    val needsAName = from?.bool("needs_a_name") == true
    if (needsAName) ProfileField("Name", "Such as Work", name) { name = it }
    ProfileField("API key", signIn.from?.str("starts").orEmpty(), key, secret = true) { key = it }
    val about = if (from == null) "Your agents use it from their next turn, and your gateway deletes the old one."
    else "Your gateway keeps it for all your devices. It can't be read back."
    Text(about, style = Type.note, color = look.quiet)
    if (from != null) RowGroup("Agents that may use it") {
        for (agent in all) {
            val its = agent.str("harness")
            AgentRow(agent, its in agents) { agents = if (its in agents) agents - its else agents + its }
        }
    }
    val isReady = key.isNotBlank() && (from == null || agents.isNotEmpty()) && (!needsAName || name.isNotBlank())
    val button = if (from == null) "Replace key" else "Next"
    SubmitButton(if (signIn.busy) "Checking it" else button, isReady && !signIn.busy) {
        scope.launch { signIn.send { signIn.submitProvider(key, name, agents) } }
    }
}

@Composable
private fun ProviderOAuthSignIn(signIn: SignIn) {
    val look = LocalLook.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val site = signIn.pickedOAuth?.str("name") ?: signIn.existing?.str("name") ?: "the provider"
    if (signIn.providerOAuthStarted) {
        val state = signIn.gateway.providerSignIn
        val stage = state?.str("stage") ?: "starting"
        val deviceCode = state?.str("code").orEmpty()
        val url = state?.str("url").orEmpty()
        when (stage) {
            "starting" -> Waiting("Getting the page to sign in on…")
            "waiting" -> if (deviceCode.isNotEmpty() && url.isNotEmpty()) {
                Text("Sign in on $site's page in your browser, and enter this code there.", style = Type.reading, color = look.quiet)
                SettingsGroup {
                    Panel {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            SelectionContainer(Modifier.weight(1f)) {
                                Text(deviceCode, style = Type.mono(Size.title, FontWeight.SemiBold), letterSpacing = 3.sp, color = look.text)
                            }
                            PlainButton("Copy code") {
                                context.getSystemService(ClipboardManager::class.java)
                                    ?.setPrimaryClip(ClipData.newPlainText("meh", deviceCode))
                            }
                        }
                    }
                }
                OpenSignIn(signIn.gateway, site, url)
                Waiting("Waiting for you to finish there…")
            } else if (url.isNotEmpty()) {
                BrowserSignIn(signIn, site, url) { back ->
                    scope.launch { signIn.send { signIn.finishProviderOAuth(back) } }
                }
            } else {
                Waiting("Waiting for you to finish there…")
            }
            "checking" -> Waiting("Checking who's signed in…")
            else -> Waiting("Finishing sign-in…")
        }
        return
    }
    if (signIn.existing != null) {
        SubmitButton("Try again") { signIn.launchProviderOAuth(null, emptySet()) }
        return
    }
    val choice = signIn.pickedOAuth ?: return
    val all = choice.rows("agents")
    var name by remember(choice) { mutableStateOf("") }
    var agents by remember(choice) { mutableStateOf(all.map { it.str("harness") }.toSet()) }
    val needsAName = choice.bool("needs_a_name")
    if (needsAName) ProfileField("Name", "Such as Work", name) { name = it }
    Text(
        "Sign in to ${choice.str("name")} in your browser. Your gateway keeps the sign-in for all your devices.",
        style = Type.reading, color = look.quiet
    )
    RowGroup("Agents that may use it") {
        for (agent in all) {
            val its = agent.str("harness")
            AgentRow(agent, its in agents) { agents = if (its in agents) agents - its else agents + its }
        }
    }
    val isReady = agents.isNotEmpty() && (!needsAName || name.isNotBlank())
    SubmitButton("Sign in", isReady) { signIn.launchProviderOAuth(name, agents) }
    if (choice.bool("allows_key")) {
        val keyChoice = signIn.ways.rows("keys").find { it.str("id") == choice.str("id") }
        if (keyChoice != null) {
            PlainButton("Use an API key instead") { signIn.pickFrom(keyChoice) }
        }
    }
}

@Composable
private fun CloudSignIn(signIn: SignIn) {
    val scope = rememberCoroutineScope()
    var project by remember { mutableStateOf("") }
    var location by remember { mutableStateOf("global") }
    ProfileField("Google Cloud project", "my-project", project) { project = it }
    ProfileField("Location", "global", location) { location = it }
    Text(
        "${signIn.device?.str("name") ?: "This device"} signs in with the login gcloud keeps on it.",
        style = Type.note, color = LocalLook.current.quiet
    )
    SubmitButton(if (signIn.busy) "Checking it" else "Add", project.isNotBlank() && !signIn.busy) {
        scope.launch {
            signIn.send {
                signIn.submit("add_cloud_profile", "device" to signIn.deviceId, "project" to project.trim(), "location" to location.trim())
            }
        }
    }
}
