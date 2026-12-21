package tools.meh.phone

import android.content.ClipData
import android.content.ClipboardManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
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
import kotlinx.coroutines.flow.first
import org.json.JSONObject

internal enum class SignInStep { Choose, Installing, Checking, Agent, ChatGpt, Key, Cloud }

internal class ProfileSessions : ViewModel() {
    private val sessions = mutableMapOf<String, SignIn>()

    internal fun session(id: String, gateway: Gateway, existing: JSONObject?, device: String?) =
        sessions.getOrPut(id) { SignIn(gateway, existing, device, viewModelScope) }

    fun close(id: String) {
        sessions.remove(id)?.choose()
    }
}

internal class SignIn(
    val gateway: Gateway,
    val existing: JSONObject?,
    initialDevice: String?,
    private val scope: CoroutineScope
) {
    private var active: Job? = null
    var added by mutableStateOf<String?>(null)
    val agents get() = gateway.state.rows("agent_choices")
    val workers get() = gateway.onlineWorkers
    var deviceId by mutableStateOf(initialDevice ?: workers.firstOrNull()?.str("id").orEmpty())
    var harness by mutableStateOf(existing?.str("harness") ?: agents.firstOrNull()?.str("harness").orEmpty())
    var group by mutableStateOf(existing?.str("group").orEmpty())
    var method by mutableStateOf(existing?.str("sign_in_method").orEmpty())
    var step by mutableStateOf(SignInStep.Choose)
    var terminal by mutableStateOf("")
    var reply by mutableStateOf(JSONObject())
    var busy by mutableStateOf(false)
    var trouble by mutableStateOf<String?>(null)
    val device get() = workers.find { it.str("id") == deviceId }
    val agent get() = agents.find { it.str("harness") == harness }
    val title get() = when (step) {
        SignInStep.Choose -> if (existing == null) "Add profile" else "Sign in to ${existing.str("name")}"
        SignInStep.Installing -> "Installing ${agent?.str("name") ?: "agent"}"
        SignInStep.Checking -> "Checking sign-in"
        SignInStep.Agent -> "Sign in on ${device?.str("name") ?: "device"}"
        SignInStep.ChatGpt -> "Sign in to ChatGPT"
        SignInStep.Key -> agent?.str("key_title") ?: "Add an API key"
        SignInStep.Cloud -> "Use a Google Cloud project"
    }

    fun choose() {
        active?.cancel()
        active = null
        step = SignInStep.Choose
        method = ""
        trouble = null
        reply = JSONObject()
    }

    suspend fun attempt(block: suspend () -> Unit) {
        trouble = null
        try {
            block()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            val message = reply.str("complaint").ifEmpty { error.message ?: "Couldn't sign in." }
            if (step == SignInStep.Installing || step == SignInStep.Checking || step == SignInStep.Agent && terminal.isEmpty()) choose()
            trouble = message
        }
    }

    fun startOnce() {
        if (active == null && method.isNotEmpty()) {
            active = scope.launch(start = CoroutineStart.LAZY) { attempt { start() } }
            active?.start()
        }
    }

    private suspend fun start() {
        val selected = device
        if (selected == null) {
            choose()
            trouble = "None of your devices are online."
            return
        }
        if (harness !in selected.strings("agents")) {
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
            else -> choose()
        }
    }

    suspend fun submit(kind: String, vararg values: Pair<String, Any?>) {
        val asked = json("ask" to kind, "profile" to existing?.str("id"), "group" to group.ifBlank { null }, *values)
        val result = gateway.request(asked) as JSONObject
        added = result.getString("profile")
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

    suspend fun sendCode(code: String) {
        if (terminal.isEmpty()) return
        gateway.request(json(
            "ask" to "send_agent_sign_in_code", "device" to deviceId,
            "terminal" to terminal, "code" to code.trim()
        ))
        reply = json("stage" to "checking")
    }

    private suspend fun subscription() {
        val selected = deviceId
        step = SignInStep.Checking
        val asked = json(
            "ask" to "start_agent_sign_in", "device" to selected,
            "harness" to harness, "profile" to existing?.str("id")
        )
        val started = withContext(NonCancellable) { gateway.request(asked) as JSONObject }
        val id = started.getString("terminal")
        var ended = false
        try {
            currentCoroutineContext().ensureActive()
            terminal = id
            step = SignInStep.Agent
            while (true) {
                snapshotFlow { gateway.lock.active }.first { it }
                reply = gateway.request(json("ask" to "poll_agent_sign_in", "device" to selected, "terminal" to id)) as JSONObject
                if (reply.str("stage") == "done") break
                delay(400)
            }
            ended = true
            step = SignInStep.Checking
            submit("finish_agent_sign_in", "device" to selected, "harness" to harness)
        } finally {
            if (!ended) gateway.ask("cancel_agent_sign_in", "device" to selected, "terminal" to id)
            if (terminal == id) terminal = ""
        }
    }
}

@Composable
fun AddProfileSheet(
    gateway: Gateway,
    existing: JSONObject? = null,
    initialDevice: String? = null,
    dismiss: () -> Unit,
    done: (String) -> Unit = {}
) {
    val look = LocalLook.current
    val activity = LocalActivity.current as ComponentActivity
    val sessions = remember(activity) { ViewModelProvider(activity)[ProfileSessions::class.java] }
    val id = rememberSaveable(gateway.you, existing?.str("id"), initialDevice) { UUID.randomUUID().toString() }
    val signIn = remember(id) { sessions.session(id, gateway, existing, initialDevice) }
    DisposableEffect(id) {
        onDispose {
            if (!activity.isChangingConfigurations && !gateway.lock.covered) sessions.close(id)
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
        Row(Modifier.fillMaxWidth().height(Size.bar), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.width(80.dp).height(Size.row).press {
                if (cancel) dismiss() else signIn.choose()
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
                            signIn.submit("add_found_profile", "harness" to signIn.harness, "account" to account)
                        }
                    }
                }
                SignInStep.Installing -> Waiting(
                    "Installing ${signIn.agent?.str("name")} on ${signIn.device?.str("name")}. This can take a minute."
                )
                SignInStep.Checking -> Waiting("Checking who's signed in…")
                SignInStep.Agent -> AgentSignIn(signIn)
                SignInStep.ChatGpt -> PlanSignIn(signIn) { back -> scope.launch { signIn.attempt { signIn.finishPlan(back) } } }
                SignInStep.Key -> KeySignIn(signIn)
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
    if (signIn.agents.isNotEmpty() && signIn.existing == null) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Agent", style = Type.heading, color = look.text)
            Segments(signIn.agents.map { it.str("harness") to it.str("short_name") }, signIn.harness) {
                signIn.harness = it
            }
        }
    }
    val agent = signIn.agent ?: return
    RowGroup("Way to sign in") {
        for (found in accounts.filter { it.str("harness") == signIn.harness }) {
            Setting(found.str("name"), found.str("detail")) {
                foundAccount(found.getJSONObject("account"))
            }
        }
        for (way in agent.rows("ways")) {
            Setting(way.str("name"), way.str("detail")) { signIn.method = way.str("by") }
        }
    }
    if (signIn.gateway.state.strings("groups").isNotEmpty()) {
        GroupPicker(signIn.gateway, signIn.group) { signIn.group = it.orEmpty() }
    }
}

@Composable
private fun Waiting(words: String) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        CircularProgressIndicator(Modifier.size(Size.icon), color = look.quiet, trackColor = Color.Transparent, strokeWidth = 2.dp)
        Text(words, style = Type.control, color = look.quiet)
    }
}

@Composable
private fun SubmitButton(words: String, enabled: Boolean = true, action: () -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.fillMaxWidth().heightIn(min = Size.row).press(enabled, action)
            .background(if (enabled) look.text else look.raise3, RoundedCornerShape(Rounded.control)),
        contentAlignment = Alignment.Center
    ) {
        Text(words, style = Type.sans(Size.control, FontWeight.SemiBold), color = if (enabled) look.ink else look.faint)
    }
}

@Composable
private fun OpenSignIn(signIn: SignIn, site: String) {
    SubmitButton("Open $site sign-in page") {
        signIn.gateway.ask("open_link", "url" to signIn.reply.str("url"))
    }
}

@Composable
private fun AgentSignIn(signIn: SignIn) {
    val look = LocalLook.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val site = signIn.agent?.str("site_name") ?: "the provider"
    val deviceCode = signIn.reply.str("code")
    when (signIn.reply.str("stage")) {
        "", "starting" -> Waiting("Getting the page to sign in on…")
        "open" -> if (deviceCode.isNotEmpty()) {
            Text("Sign in on $site's page in your browser, and enter this code there.", style = Type.reading, color = look.quiet)
            SettingsGroup {
                Panel {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        SelectionContainer(Modifier.weight(1f)) {
                            Text(deviceCode, style = Type.mono(22.sp, FontWeight.SemiBold), letterSpacing = 3.sp, color = look.text)
                        }
                        PlainButton("Copy code") {
                            context.getSystemService(ClipboardManager::class.java)
                                ?.setPrimaryClip(ClipData.newPlainText("meh", deviceCode))
                        }
                    }
                }
            }
            OpenSignIn(signIn, site)
            Waiting("Waiting for you to finish there…")
        } else {
            var code by remember { mutableStateOf("") }
            Text(
                "Sign in on $site's page in your browser, then paste the code or callback URL back here.",
                style = Type.reading, color = look.quiet
            )
            OpenSignIn(signIn, site)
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
private fun PlanSignIn(signIn: SignIn, submit: (String) -> Unit) {
    var back by remember { mutableStateOf("") }
    Text(
        "Sign in on ChatGPT's page in your browser. If it doesn't hand you back automatically, paste the final page address below.",
        style = Type.reading, color = LocalLook.current.quiet
    )
    OpenSignIn(signIn, "ChatGPT")
    ProfileField("Callback URL", "http://127.0.0.1:…", back) { back = it }
    SubmitButton(if (signIn.busy) "Checking" else "Continue", back.isNotBlank() && !signIn.busy) {
        submit(back)
    }
}

@Composable
private fun KeySignIn(signIn: SignIn) {
    val scope = rememberCoroutineScope()
    var key by remember { mutableStateOf("") }
    ProfileField("API key", signIn.agent?.str("key_placeholder") ?: "sk-…", key, secret = true) { key = it }
    Text(
        "Your gateway keeps it for all your devices. It can't be read back.",
        style = Type.note, color = LocalLook.current.quiet
    )
    SubmitButton(if (signIn.busy) "Checking it" else "Add", key.isNotBlank() && !signIn.busy) {
        scope.launch {
            signIn.send {
                signIn.submit("add_key_profile", "device" to signIn.deviceId, "harness" to signIn.harness, "key" to key.trim())
            }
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
