package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlinx.coroutines.launch
import org.json.JSONObject

internal val Gateway.manages: Boolean get() = view.manages

internal val Gateway.onlineWorkers: List<DeviceInfo>
    get() = devices.devices.filter { it.worker && it.isOnline }

@Composable
internal fun ProfilesScreen(gateway: Gateway, back: () -> Unit, open: (String) -> Unit) {
    val profiles = gateway.view.profiles
    val summary = gateway.view.settings
    val look = LocalLook.current
    FollowUsage(gateway, "page")
    var adding by rememberSaveable { mutableStateOf(false) }
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(profiles, query) {
        if (query.isEmpty()) profiles
        else profiles.filter { profile ->
            profile.name.contains(query, ignoreCase = true) ||
                profile.account.contains(query, ignoreCase = true) ||
                profile.agent.contains(query, ignoreCase = true) ||
                profile.group.orEmpty().contains(query, ignoreCase = true)
        }
    }
    SettingsPage("Profiles", back, trailing = {
        when {
            !gateway.manages -> {}
            gateway.onlineWorkers.isNotEmpty() -> IconButton("plus", "Add profile") { adding = true }
            else -> Box(Modifier.size(Size.row), Alignment.Center) { Icon("plus", Size.iconAlone, look.faint) }
        }
    }) {
        if (summary.searchProfiles || typed.isNotEmpty()) {
            FilterField("Search profiles", typed, hasIcon = true) { typed = it }
        }
        if (profiles.isEmpty()) {
            NoProfiles(gateway, "A profile is a plan or a key, and the agents that use it.", open)
            return@SettingsPage
        }
        if (shown.isEmpty()) {
            Text("No matches.", style = Type.control, color = look.quiet)
            return@SettingsPage
        }
        SettingsGroup {
            for (profile in shown) {
                Setting(
                    profile.name, profile.says,
                    isEmphasized = profile.isLow, tag = profile.group.orEmpty(),
                    aloud = profile.aloud,
                    leading = { Icon(profile.icon, 22.dp, look.code) },
                    trailing = {
                        if (profile.needsYou) StateMark(RowState.NeedsYou)
                        else if (profile.hasUpdate) Icon("arrow-up", 14.dp, look.quiet)
                    }
                ) { open(profile.id) }
            }
        }
        if (query.isEmpty()) {
            gateway.usage?.let { UsedByDay(it.str("period"), it) }
        }
    }
    if (adding) AddProfileSheet(gateway, dismiss = { adding = false }, done = open)
}

@Composable
internal fun NoProfiles(gateway: Gateway, words: String, open: (String) -> Unit) {
    var adding by rememberSaveable { mutableStateOf(false) }
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Text(words, style = Type.reading, color = look.quiet)
        if (!gateway.manages) {
            Text("Add one in the desktop app.", style = Type.control, color = look.quiet)
        } else if (gateway.onlineWorkers.isNotEmpty()) {
            PlainButton("Add profile") { adding = true }
        } else {
            Text("None of your devices are online, so there's nowhere to sign in.", style = Type.control, color = look.quiet)
        }
    }
    if (adding) AddProfileSheet(gateway, dismiss = { adding = false }, done = open)
}

@Composable
internal fun ProfileScreen(gateway: Gateway, profile: ProfileInfo?, back: () -> Unit) {
    if (profile == null) {
        SettingsPage("Profile", back) {}
        return
    }
    val look = LocalLook.current
    val id = profile.id
    val name = profile.name
    val needs = profile.signInOn.orEmpty()
    val key = profile.key
    var signingIn by rememberSaveable(id) { mutableStateOf<String?>(null) }
    var pickingModels by rememberSaveable(id) { mutableStateOf(false) }
    var dialog by remember { mutableStateOf<String?>(null) }
    var editingEnv by remember { mutableStateOf<Pair<String, String>?>(null) }
    var menu by remember { mutableStateOf(false) }

    var isAskingAgent by rememberSaveable(id) { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<String?>(null) }
    var envTrouble by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    FollowUsage(gateway, "profile")

    fun askAgent(ask: String) {
        if (isAskingAgent) return
        isAskingAgent = true
        trouble = null
        scope.launch {
            try {
                gateway.request(json("ask" to ask, "harness" to profile.harness))
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                trouble = error.message ?: "Couldn't reach your gateway."
            } finally {
                isAskingAgent = false
            }
        }
    }

    fun group(value: String?) {
        gateway.ask("group_profile", "profile" to id, "group" to value)
    }

    suspend fun setEnv(envName: String, envValue: String?): String? {
        return try {
            val payload = json("ask" to "set_profile_env", "profile" to id, "name" to envName)
            if (envValue != null) payload.put("value", envValue)
            gateway.request(payload)
            null
        } catch (error: kotlinx.coroutines.CancellationException) {
            throw error
        } catch (error: Exception) {
            error.message ?: "Couldn't reach your gateway."
        }
    }

    suspend fun pasteEnv(text: String) = try {
        gateway.request(json("ask" to "paste_profile_env", "profile" to id, "text" to text)) as? JSONObject
    } catch (error: kotlinx.coroutines.CancellationException) {
        throw error
    } catch (_: Exception) {
        null
    }

    SettingsPage(name, back, profile.account, spacing = 28.dp, trailing = {
        if (gateway.manages) Box {
            IconButton("ellipsis", "More") { menu = true }
            Menu(menu, { menu = false }, 192.dp) {
                MenuChoice("Rename") {
                    menu = false
                    dialog = "rename"
                }
                if (key != null && !profile.isOauthProvider) {
                    MenuChoice("Replace key…") {
                        menu = false
                        signingIn = ""
                    }
                }
                if (profile.canSignInAgain) {
                    MenuChoice("Sign in again") {
                        menu = false
                        signingIn = needs
                    }
                }
                Spacer(Modifier.fillMaxWidth().height(1.dp).background(look.line))
                MenuChoice("Remove…") {
                    menu = false
                    dialog = "remove"
                }
            }
        }
    }) {
        if (profile.needs != null) {
            SettingsGroup {
                Panel {
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        StateMark(RowState.NeedsYou)
                        Text(profile.needs, Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                        if (profile.signInButton != null) {
                            PlainButton(profile.signInButton) { signingIn = needs }
                        }
                    }
                }
            }
        } else if (profile.lacksAModel && key != null) {
            SettingsGroup {
                Panel {
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        StateMark(RowState.NeedsYou)
                        Text("No model selected", Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                        if (gateway.manages) {
                            PlainButton("Choose models") { pickingModels = true }
                        }
                    }
                }
            }
        }
        val usage = gateway.usage
        val used = usage?.rows("profiles")?.find { it.str("id") == id }
        val pace = used?.takeIf { it.rows("windows").isNotEmpty() }?.str("note").orEmpty()
        if (key != null) KeyLimits(gateway, key, pace)
        profile.limits?.let { LimitsGroup(it, pace) }
        if (used != null) UsedByDay(usage.str("period"), used)
        val devices = profile.devices
        val env = profile.env
        val update = profile.agentUpdate
        if (gateway.manages || devices.isNotEmpty() || update != null) RowGroup("Setup") {
            if (gateway.manages) GroupRow(gateway, profile.group.orEmpty(), { dialog = "group" }, ::group)
            if (devices.isNotEmpty()) FoldingRow("Devices", profile.devicesSay) {
                for (device in devices) DeviceRow(device) { signingIn = device.id }
            }
            if (update != null) {
                val isBehind = update.behind.isNotEmpty()
                val opens = isBehind || update.wasChecked
                FoldingRow(update.name, update.title, startsOpen = isBehind, opens = opens) {
                    AgentUpdate(update, isAskingAgent, ::askAgent)
                }
            }
        }
        if (gateway.manages || env.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                RowGroup("Environment") {
                    for (entry in env) {
                        val envKey = entry.name
                        val envVal = entry.value
                        Panel {
                            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                                Column(
                                    Modifier.weight(1f).then(
                                        if (gateway.manages) Modifier.press { editingEnv = envKey to envVal } else Modifier
                                    ),
                                    verticalArrangement = Arrangement.spacedBy(2.dp)
                                ) {
                                    Text(envKey, style = Type.code, color = look.text)
                                    Text(envVal.ifEmpty { "\"\"" }, style = Type.control, color = look.quiet)
                                }
                                if (gateway.manages) {
                                    IconButton("x", "Remove $envKey") {
                                        envTrouble = null
                                        scope.launch {
                                            envTrouble = setEnv(envKey, null)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if (gateway.manages) {
                        Setting("Add variable", leading = { Icon("plus", 14.dp, look.quiet) }) {
                            envTrouble = null
                            dialog = "add_env"
                        }
                    }
                }
                Text(
                    "Passed to the agent on every device. Not for secrets.",
                    style = Type.control,
                    color = look.quiet,
                    modifier = Modifier.padding(horizontal = 4.dp)
                )
                envTrouble?.let { FailedLine(it) }
            }
        }
        if (key != null) KeySections(gateway, key, name)
        trouble?.let { FailedLine(it) }
    }
    when (dialog) {
        "rename" -> NameDialog("Rename profile", "Rename", "Name", name, { dialog = null }) {
            gateway.ask("rename_profile", "profile" to id, "name" to it)
        }
        "group" -> NameDialog("New group", "Save", "Group name", "", { dialog = null }, ::group)
        "add_env" -> EnvDialog({ dialog = null }, ::setEnv, ::pasteEnv) { envTrouble = it }
        "remove" -> ConfirmAction("Remove $name?", "Remove profile", { dialog = null }, {
            gateway.ask("remove_profile", "profile" to id)
            back()
        }, removes = true) {
            Text(profile.removeSummary, style = Type.reading, color = look.quiet)
        }
    }
    editingEnv?.let { (envKey, envVal) ->
        EnvValueDialog("Value for $envKey", envVal, { editingEnv = null }) { updated ->
            setEnv(envKey, updated)
        }
    }
    signingIn?.let { device ->
        AddProfileSheet(gateway, profile, device.ifBlank { null }, { signingIn = null })
    }
    if (pickingModels && key != null) {
        Sheet({ pickingModels = false }, large = true) {
            ModelsPage(gateway, key, name) { pickingModels = false }
        }
    }
}

@Composable
private fun DeviceRow(device: ProfileDevice, signIn: () -> Unit) {
    val look = LocalLook.current
    Panel {
        Row(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.width(20.dp), Alignment.Center) { Icon(device.icon) }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(device.name, style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                Text(device.detail, style = Type.control, color = look.quiet)
            }
            if (device.signedIn) Icon("check", color = look.open)
            else if (device.canSignIn) PlainButton("Sign in", action = signIn)
        }
    }
}

private val AgentUpdateInfo.wasChecked get() = checked.isNotEmpty() || action != null

@Composable
private fun AgentUpdate(update: AgentUpdateInfo, isAsking: Boolean, ask: (String) -> Unit) {
    val look = LocalLook.current
    if (update.wasChecked) Panel {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(update.checked, Modifier.weight(1f), style = Type.control, color = look.quiet)
            when (update.action) {
                AgentUpdateAction.Update -> PlainButton(if (isAsking) "Updating…" else "Update now") { ask("update_agent") }
                AgentUpdateAction.Check -> PlainButton(if (isAsking) "Checking…" else "Check now") { ask("check_agent") }
                null -> {}
            }
        }
    }
    for (row in update.behind) {
        Panel {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(row.name, style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                    val words = row.words
                    if (words.isNotEmpty()) {
                        Text(words, style = Type.control, color = if (row.wentWrong) look.failed else look.quiet)
                    }
                }
                val version = row.version
                if (version.isNotEmpty()) Text(version, style = Type.code, color = look.quiet)
            }
        }
    }
}

@Composable
private fun FoldingRow(
    label: String, value: String, startsOpen: Boolean = false, opens: Boolean = true, content: @Composable () -> Unit
) {
    var isOpen by rememberSaveable(label) { mutableStateOf(startsOpen) }
    val look = LocalLook.current
    val folds = Modifier.press { isOpen = !isOpen }.semantics(mergeDescendants = true) {
        stateDescription = if (isOpen) "Expanded" else "Collapsed"
    }
    Box(if (opens) folds else Modifier) {
        Panel(isSlim = true) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(label, Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                Text(value, style = Type.control, color = look.quiet)
                if (opens) Icon("chevron-down", 12.dp, modifier = Modifier.rotate(if (isOpen) 180f else 0f))
            }
        }
    }
    if (opens && isOpen) content()
}

@Composable
internal fun GroupPicker(gateway: Gateway, chosen: String, choose: (String?) -> Unit) {
    RowGroup("Group") { GroupRow(gateway, chosen, choose = choose) }
}

@Composable
private fun GroupRow(gateway: Gateway, chosen: String, new: (() -> Unit)? = null, choose: (String?) -> Unit) {
    val look = LocalLook.current
    Panel(isSlim = true) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            Text("Group", Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
            MenuButton(chosen.ifEmpty { "None" }) { close ->
                MenuChoice("None", isOn = chosen.isEmpty()) {
                    close()
                    choose(null)
                }
                for (group in gateway.view.groups) {
                    MenuChoice(group, isOn = group == chosen) {
                        close()
                        choose(group)
                    }
                }
                if (new != null) MenuChoice("New group…") {
                    close()
                    new()
                }
            }
        }
    }
}

@Composable
internal fun MenuButton(label: String, content: @Composable (() -> Unit) -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.height(Size.row).press { menu = true },
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(label, style = Type.control, color = LocalLook.current.quiet)
            Icon("chevron-down", 12.dp)
        }
        Menu(menu, { menu = false }) { content { menu = false } }
    }
}

@Composable
internal fun NameDialog(
    title: String, action: String, label: String, initial: String, close: () -> Unit, change: (String) -> Unit
) {
    var typed by remember { mutableStateOf(initial) }
    ConfirmAction(title, action, close, {
        if (typed.isNotBlank()) change(typed.trim())
        close()
    }) {
        ProfileField(label, label, typed, focused = true) { typed = it }
    }
}

@Composable
private fun EnvDialog(
    close: () -> Unit,
    add: suspend (String, String) -> String?,
    paste: suspend (String) -> JSONObject?,
    refuse: (String?) -> Unit
) {
    var key by remember { mutableStateOf("") }
    var value by remember { mutableStateOf("") }
    var trouble by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    ConfirmAction("Add environment variable", "Add", close, {
        val trimmed = key.trim()
        if (trimmed.isEmpty() || saving) return@ConfirmAction
        saving = true
        trouble = null
        scope.launch {
            val error = add(trimmed, value)
            saving = false
            if (error == null) close() else trouble = error
        }
    }) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ProfileField("Name", "NAME", key, focused = true) {
                val isTypedByHand = '=' in key && abs(it.length - key.length) <= 1
                key = it
                trouble = null
                if ('=' in it && !isTypedByHand) scope.launch {
                    val pasted = paste(it)
                    val variable = pasted?.obj("variable")
                    val added = pasted?.obj("added")
                    if (variable != null && key == it) {
                        key = variable.str("name")
                        value = variable.str("value")
                    } else if (added != null) {
                        refuse(added.str("refused").ifEmpty { null })
                        close()
                    }
                }
            }
            ProfileField("Value", "Value", value) {
                value = it
                trouble = null
            }
            trouble?.let { FailedLine(it) }
        }
    }
}

@Composable
private fun EnvValueDialog(title: String, initial: String, close: () -> Unit, save: suspend (String) -> String?) {
    var value by remember { mutableStateOf(initial) }
    var trouble by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    ConfirmAction(title, "Save", close, {
        if (saving) return@ConfirmAction
        saving = true
        trouble = null
        scope.launch {
            val error = save(value)
            saving = false
            if (error == null) close() else trouble = error
        }
    }) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ProfileField("Value", "Value", value, focused = true) {
                value = it
                trouble = null
            }
            trouble?.let { FailedLine(it) }
        }
    }
}

@Composable
internal fun ProfileField(
    label: String, prompt: String, text: String, secret: Boolean = false, focused: Boolean = false, change: (String) -> Unit
) {
    val look = LocalLook.current
    val focus = remember { FocusRequester() }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, style = Type.sans(Size.note, FontWeight.SemiBold), color = look.quiet)
        BasicTextField(
            text, change,
            Modifier.fillMaxWidth().height(Size.row).typingGround()
                .padding(horizontal = 12.dp).focusRequester(focus).semantics { contentDescription = label },
            textStyle = Type.control.copy(color = look.text),
            cursorBrush = SolidColor(look.text),
            keyboardOptions = KeyboardOptions(
                keyboardType = if (secret) KeyboardType.Password else KeyboardType.Text,
                autoCorrectEnabled = false
            ),
            visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
            singleLine = true,
            decorationBox = { field ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (text.isEmpty()) Text(prompt, style = Type.control, color = look.quiet)
                    field()
                }
            }
        )
        if (focused) LaunchedEffect(Unit) { focus.requestFocus() }
    }
}
