package tools.meh.phone

import android.content.Intent
import android.provider.Settings as AndroidSettings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun SettingsScreen(
    gateway: Gateway,
    showSidebar: (() -> Unit)?,
    initial: String,
    openThread: (String) -> Unit,
    openPage: (Where) -> Unit
) {
    var path by rememberSaveable(initial) {
        val pages = when (initial.substringBefore(':')) {
            "settings" -> listOf(initial)
            "profile" -> listOf("settings", "profiles", initial)
            "device" -> listOf("settings", "devices", initial)
            "connector" -> listOf("settings", "connectors", initial)
            "skill_source", "skill-source" -> {
                val normalized = if (initial.startsWith("skill-source")) {
                    "skill_source" + initial.removePrefix("skill-source")
                } else {
                    initial
                }
                listOf("settings", "skills", normalized)
            }
            "extension" -> listOf("settings", "extensions", initial)
            "words" -> listOf("settings", "speech", initial)
            "credits" -> listOf("settings", "about", initial)
            "licenses" -> listOf("settings", "about", "credits", initial)
            else -> listOf("settings", initial)
        }
        mutableStateOf(pages)
    }
    val pages = rememberSaveableStateHolder()
    val page = path.last()
    val profiles = gateway.state.rows("profiles")
    val devices = gateway.state.rows("devices")
    val connectors = gateway.state.rows("connectors")
    val skillSources = gateway.state.rows("skill_sources")
    val extensions = gateway.state.rows("extensions")
    val device = deviceKind()
    fun open(name: String) {
        path = path + name
    }
    fun openProfile(id: String) = open("profile:$id")
    fun back() {
        if (path.size > 1) {
            pages.removeState(page)
            path = path.dropLast(1)
        }
    }

    BackHandler(path.size > 1 && !LocalUnderThreads.current, ::back)
    pages.SaveableStateProvider(page) {
        when (page.substringBefore(':')) {
            "profiles" -> ProfilesScreen(gateway, ::back, ::openProfile)
            "profile" -> {
                val id = page.substringAfter(':', profiles.firstOrNull()?.str("id").orEmpty())
                ProfileScreen(gateway, profiles.find { it.str("id") == id }, ::back)
            }
            "devices" -> DevicesScreen(gateway, devices, device, ::back) { open("device:$it") }
            "device" -> {
                val workers = devices.filter { it.bool("worker") }
                val shown = workers.firstOrNull { it.rows("needs").isNotEmpty() } ?: workers.firstOrNull()
                val id = page.substringAfter(':', shown?.str("id").orEmpty())
                DeviceScreen(gateway, devices.find { it.str("id") == id }, device, ::back, openThread)
            }
            "connectors" -> ConnectorsScreen(gateway, ::back) { open("connector:$it") }
            "connector" -> {
                val id = page.substringAfter(':', connectors.firstOrNull()?.str("id").orEmpty())
                ConnectorScreen(gateway, connectors.find { it.str("id") == id }, ::back) { open("skill_source:$it") }
            }
            "skills" -> SkillsScreen(gateway, ::back) { open("skill_source:$it") }
            "skill_source" -> {
                val id = page.substringAfter(':', skillSources.firstOrNull()?.str("id").orEmpty())
                SkillSourceScreen(
                    gateway = gateway,
                    source = skillSources.find { it.str("id") == id },
                    back = ::back,
                    openConnector = { open("connector:$it") },
                    openExtension = { open("extension:$it") }
                )
            }
            "extensions" -> ExtensionsScreen(gateway, ::back) { open("extension:$it") }
            "extension" -> {
                val id = page.substringAfter(':', extensions.firstOrNull()?.str("id").orEmpty())
                ExtensionScreen(
                    gateway = gateway,
                    item = extensions.find { it.str("id") == id },
                    back = ::back,
                    openProfile = ::openProfile,
                    openSkills = { open("skill_source:$it") },
                    openPage = openPage
                )
            }
            "speech" -> SpeechScreen(gateway, ::back) { open("words") }
            "words" -> WordsScreen(gateway, ::back)
            "about" -> AboutScreen(gateway, ::back) { open("credits") }
            "credits" -> CreditsScreen(gateway.theme, ::back) { open("licenses") }
            "licenses" -> LicensesScreen(::back)
            else -> Settings(gateway, device, showSidebar, ::open)
        }
    }
    if (page == "themes") Themes(gateway, ::back)
}

@Composable
fun SettingsBar(
    title: String,
    back: (() -> Unit)?,
    note: String = "",
    showSidebar: (() -> Unit)? = null,
    backToThreads: Boolean = false,
    trailing: @Composable () -> Unit = {}
) {
    val look = LocalLook.current
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val margin = ReadingColumn.within(maxWidth).margin
        val inset = margin - (Size.row - Size.iconAlone) / 2
        val start = if (back != null || showSidebar != null) inset else margin
        Row(
            Modifier.fillMaxWidth().height(Size.bar.grown).padding(start = start, end = inset),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (back != null) IconButton("chevron-left", "Back", action = back)
            else if (showSidebar != null) ShowSidebarButton(backToThreads, showSidebar)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(title, Modifier.semantics { heading() }, style = Type.barTitle, color = look.text,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (note.isNotEmpty()) {
                    Text(note, style = Type.besideTitle, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            trailing()
        }
    }
}

@Composable
fun SettingsPage(
    title: String,
    back: (() -> Unit)?,
    note: String = "",
    showSidebar: (() -> Unit)? = null,
    backToThreads: Boolean = false,
    spacing: Dp = 24.dp,
    trailing: @Composable () -> Unit = {},
    content: @Composable ColumnScope.() -> Unit
) {
    BoxWithConstraints(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
        val margin = ReadingColumn.within(maxWidth).margin
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            SettingsBar(title, back, note, showSidebar, backToThreads, trailing)
            Column(
                Modifier.widthIn(max = 640.dp).fillMaxWidth().verticalScroll(rememberScrollState())
                    .padding(horizontal = margin, vertical = 16.dp),
                verticalArrangement = Arrangement.spacedBy(spacing),
                content = content
            )
        }
    }
}

@Composable
internal fun Setting(
    title: String,
    detail: String = "",
    isFaint: Boolean = false,
    isEmphasized: Boolean = false,
    tag: String = "",
    aloud: String = "",
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    open: () -> Unit
) {
    val look = LocalLook.current
    val spoken = if (aloud.isEmpty()) Modifier else Modifier.clearAndSetSemantics { contentDescription = aloud }
    Box(Modifier.press(action = open).then(spoken)) {
        Panel {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                if (leading != null) Box(Modifier.width(24.dp), contentAlignment = Alignment.Center) { leading() }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            title, Modifier.weight(1f, fill = false),
                            style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text,
                            maxLines = 1, overflow = TextOverflow.Ellipsis
                        )
                        if (tag.isNotEmpty()) Text(
                            tag,
                            Modifier.background(look.raise2, RoundedCornerShape(Rounded.control)).padding(horizontal = 6.dp),
                            style = Type.note, color = look.quiet, maxLines = 1
                        )
                    }
                    if (detail.isNotEmpty()) {
                        Text(
                            detail, Modifier.alpha(if (isFaint) 0.6f else 1f), style = Type.control,
                            color = if (isEmphasized) look.text else look.quiet,
                            maxLines = if (leading == null) Int.MAX_VALUE else 1, overflow = TextOverflow.Ellipsis
                        )
                    }
                }
                trailing?.invoke()
                Icon("chevron-right", 14.dp)
            }
        }
    }
}

@Composable
internal fun HubRow(
    icon: String,
    title: String,
    value: String = "",
    needsYou: Boolean = false,
    open: () -> Unit
) {
    val look = LocalLook.current
    val spoken = when {
        value.isEmpty() && !needsYou -> ""
        value.isEmpty() -> "$title, needs you"
        needsYou -> "$title, $value, needs you"
        else -> ""
    }
    Setting(title, aloud = spoken, leading = { Icon(icon) }, trailing = {
        if (value.isNotEmpty()) Text(value, style = Type.control, color = look.quiet)
        if (needsYou) StateMark("needs_you")
    }, open = open)
}

@Composable
private fun NotifyRow(gateway: Gateway) {
    val look = LocalLook.current
    val summary = gateway.state.obj("settings")
    if (gateway.notifications.isDenied) {
        Panel {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(Modifier.width(24.dp), Alignment.Center) { Icon(Icons.notifications) }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(
                        "Notifications are off",
                        style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text
                    )
                    Text(
                        "Turn them on in system settings to hear from meh.",
                        style = Type.control, color = look.quiet
                    )
                }
                PlainButton("Settings") {
                    val intent = Intent(AndroidSettings.ACTION_APP_NOTIFICATION_SETTINGS)
                        .putExtra(AndroidSettings.EXTRA_APP_PACKAGE, gateway.context.packageName)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    gateway.context.startActivity(intent)
                }
            }
        }
    } else {
        val isOn = summary?.optBoolean("notify_finished", true) ?: true
        Box(
            Modifier.press { gateway.setNotifyFinished(!isOn) }.semantics(mergeDescendants = true) {
                role = Role.Switch
                toggleableState = ToggleableState(isOn)
            }
        ) {
            Panel {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Box(Modifier.width(24.dp), Alignment.Center) { Icon(Icons.notifications) }
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                        Text(
                            "Notify me when a thread finishes",
                            style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text
                        )
                        Text(
                            "You'll always hear when one needs you.",
                            style = Type.control, color = look.quiet
                        )
                    }
                    Switch(isOn)
                }
            }
        }
    }
}

@Composable
private fun Settings(gateway: Gateway, device: String, showSidebar: (() -> Unit)?, open: (String) -> Unit) {
    val look = LocalLook.current
    val profiles = gateway.state.rows("profiles")
    val connectors = gateway.state.rows("connectors")
    val extensions = gateway.state.rows("extensions")
    val summary = gateway.state.obj("settings")
    var unpairing by remember { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<String?>(null) }
    DisposableEffect(Unit) {
        gateway.lock.trouble = null
        onDispose { gateway.lock.trouble = null }
    }
    SettingsPage("Settings", null, showSidebar = showSidebar, backToThreads = true) {
        RowGroup("Gateway") {
            HubRow(
                Icons.computer, "Devices", gateway.state.str("devices_say"),
                needsYou = summary?.bool("devices_needs_you") == true
            ) { open("devices") }
            HubRow(
                Icons.profile, "Profiles", if (profiles.isEmpty()) "" else profiles.size.toString(),
                needsYou = summary?.bool("profiles_needs_you") == true
            ) { open("profiles") }
            HubRow(
                Icons.connector, "Connectors", if (connectors.isEmpty()) "" else connectors.size.toString(),
                needsYou = summary?.bool("connectors_needs_you") == true
            ) { open("connectors") }
            HubRow(
                Icons.skill, "Skills", summary?.str("skills_say").orEmpty(),
                needsYou = summary?.bool("skills_needs_you") == true
            ) { open("skills") }
            HubRow(
                Icons.extensions, "Extensions", if (extensions.isEmpty()) "" else extensions.size.toString(),
                needsYou = summary?.bool("extensions_needs_you") == true
            ) { open("extensions") }
        }
        RowGroup("This $device") {
            Setting("Theme", leading = { ThemeMark(gateway.theme) }, trailing = {
                Text(gateway.theme.label, style = Type.control, color = look.quiet)
            }) { open("themes") }
            NotifyRow(gateway)
            HubRow("mic", "Speech to text", gateway.speech.summary) { open("speech") }
            if (gateway.lock.canChange) LockRow(gateway)
        }
        SettingsGroup {
            HubRow(Icons.meh, "About meh") { open("about") }
        }
        (trouble ?: gateway.lock.trouble)?.let { FailedLine(it) }
        SettingsGroup {
            Box(Modifier.press { unpairing = true }) {
                Panel {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                        Box(Modifier.width(24.dp), contentAlignment = Alignment.Center) { Icon(Icons.offline, color = look.failed) }
                        Text("Unpair this $device", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.failed)
                    }
                }
            }
        }
    }
    if (unpairing) {
        val name = gateway.name.ifEmpty { "your gateway" }
        ConfirmAction("Unpair this $device?", "Unpair this $device", { unpairing = false }, {
            unpairing = false
            trouble = null
            gateway.scope.launch {
                try {
                    gateway.request(json("ask" to "forget"))
                } catch (error: kotlinx.coroutines.CancellationException) {
                    throw error
                } catch (error: Exception) {
                    trouble = error.message ?: "Couldn't unpair this $device."
                }
            }
        }) {
            Text(
                when (gateway.standing) {
                    "offline" -> "It forgets $name, which can't be reached, so remove this $device there too."
                    "suspended" -> "It forgets $name. This $device is blocked, so remove it there too."
                    else -> "It forgets $name, and the gateway forgets it."
                },
                style = Type.reading, color = look.quiet
            )
        }
    }
}

@Composable
private fun DevicesScreen(
    gateway: Gateway,
    devices: List<JSONObject>,
    device: String,
    back: () -> Unit,
    open: (String) -> Unit
) {
    val look = LocalLook.current
    val areOld = gateway.state.bool("devices_are_old")
    val summary = gateway.state.obj("settings")
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(devices, query) {
        if (query.isEmpty()) devices
        else devices.filter { one ->
            one.str("name").contains(query, ignoreCase = true) ||
                one.str("system").contains(query, ignoreCase = true) ||
                one.str("agent_names").contains(query, ignoreCase = true) ||
                one.strings("tags").any { it.contains(query, ignoreCase = true) }
        }
    }
    val (computers, clients) = shown.partition { it.bool("gateway") || it.bool("worker") }
    val row = @Composable { one: JSONObject ->
        val isThis = one.bool("you")
        Setting(
            one.str("name"), if (isThis && one.isNull("mark")) "This $device" else one.str("says"),
            isFaint = areOld && !isThis, isEmphasized = one.bool("is_short") && !areOld,
            tag = if (one.bool("gateway")) "Gateway" else "",
            leading = { Icon(one.str("icon")) },
            trailing = { if (!one.isNull("mark")) StateMark(one.str("mark")) }
        ) { open(one.str("id")) }
    }
    SettingsPage("Devices", back, if (areOld) gateway.state.str("devices_say") else "") {
        if (summary?.bool("search_devices") == true || typed.isNotEmpty()) {
            FilterField("Search devices", typed, hasIcon = true) { typed = it }
        }
        if (computers.isNotEmpty()) SettingsGroup { for (one in computers) row(one) }
        if (clients.isNotEmpty()) RowGroup("Clients") { for (one in clients) row(one) }
        if (shown.isEmpty() && devices.isNotEmpty()) {
            Text("No matches.", style = Type.control, color = look.quiet)
        }
    }
}

@Composable
private fun DeviceScreen(
    gateway: Gateway,
    one: JSONObject?,
    device: String,
    back: () -> Unit,
    openThread: (String) -> Unit
) {
    val id = one?.str("id").orEmpty()
    val isWorker = one?.bool("worker") == true
    LaunchedEffect(id, isWorker) {
        if (id.isEmpty() || !isWorker) return@LaunchedEffect
        while (true) {
            gateway.ask("device_load", "device" to id)
            delay(60_000)
        }
    }
    DisposableEffect(id) {
        onDispose { gateway.ask("device_load", "device" to JSONObject.NULL) }
    }
    val state = one?.str("state").orEmpty()
    val kind = one?.str("kind").orEmpty()
    val status = when {
        one?.bool("you") == true -> "This $device"
        one?.bool("gateway") == true -> "Gateway, ${state.replaceFirstChar { it.lowercase() }}"
        !isWorker && kind.isNotEmpty() -> if (state.isEmpty()) kind else "$kind, ${state.replaceFirstChar { it.lowercase() }}"
        else -> state
    }
    val load = gateway.deviceLoad?.takeIf { it.str("device") == id }
    val areOld = gateway.state.bool("devices_are_old")
    val asOf = if (areOld) gateway.state.str("devices_say") else ""
    val note = when {
        asOf.isEmpty() -> status
        status.isEmpty() -> asOf
        else -> "$asOf: ${status.replaceFirstChar { it.lowercase() }}"
    }
    val look = LocalLook.current
    val name = one?.str("name") ?: "Device"
    val canRename = one?.bool("can_rename") == true && !areOld
    val canManage = one?.bool("can_manage") == true && !areOld
    val isSuspended = one?.bool("suspended") == true
    var menu by remember { mutableStateOf(false) }
    var dialog by remember { mutableStateOf<String?>(null) }
    SettingsPage(name, back, note, trailing = {
        if (canRename || canManage) Box {
            IconButton("ellipsis", "More") { menu = true }
            Menu(menu, { menu = false }, 192.dp) {
                if (canRename) {
                    MenuChoice("Rename") {
                        menu = false
                        dialog = "rename"
                    }
                }
                if (canManage) {
                    MenuChoice(if (isSuspended) "Unblock" else "Block") {
                        menu = false
                        if (isSuspended) gateway.resumeDevice(id)
                        else gateway.suspendDevice(id)
                    }
                    Spacer(Modifier.fillMaxWidth().height(1.dp).background(look.line))
                    MenuChoice("Remove…") {
                        menu = false
                        dialog = "remove"
                    }
                }
            }
        }
    }) {
        if (one == null) return@SettingsPage
        val needs = one.rows("needs")
        if (needs.isNotEmpty()) SettingsGroup {
            for (need in needs) NeedRow(gateway, need, areOld)
        }
        if (one.bool("worker") && load != null) {
            DeviceLoadSection(load, openThread)
        }
        val switches = one.rows("switches")
        if (switches.isNotEmpty()) {
            val canEdit = one.bool("can_change_scopes") && !areOld
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                RowGroup("Permissions") {
                    for (item in switches) {
                        val scope = item.str("scope")
                        val title = item.str("title")
                        val detail = item.str("detail")
                        val isOn = item.bool("on")
                        Box(
                            Modifier
                                .then(
                                    if (canEdit) Modifier.clickable { gateway.turnScope(id, scope, !isOn) }
                                    else Modifier
                                )
                                .clearAndSetSemantics {
                                    contentDescription = title
                                    role = Role.Switch
                                    toggleableState = ToggleableState(isOn)
                                    stateDescription = if (isOn) "On" else "Off"
                                }
                        ) {
                            Panel {
                                Row(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                        Text(title, style = Type.control, color = LocalLook.current.text)
                                        Text(detail, style = Type.note, color = LocalLook.current.quiet)
                                    }
                                    Box(Modifier.alpha(if (canEdit) 1f else 0.5f)) {
                                        Switch(isOn)
                                    }
                                }
                            }
                        }
                    }
                }
                if (one.bool("you")) {
                    Text(
                        "Change these permissions on another device.",
                        Modifier.padding(horizontal = 4.dp),
                        style = Type.note,
                        color = LocalLook.current.quiet
                    )
                }
            }
        }
        val facts = listOf(
            "System" to one.str("system"), "Graphics" to one.str("graphics"), "Version" to one.str("release"),
            "Agents" to one.str("agent_names"), "Tags" to one.strings("tags").joinToString(", ")
        ).filter { it.second.isNotEmpty() }
        if (facts.isNotEmpty()) RowGroup("Details") {
            for ((label, value) in facts) Fact(label, value)
        }
        if (one.bool("worker")) {
            load?.obj("cleaned")?.let { DeviceCleanedSection(it, openThread) }
        }
    }
    when (dialog) {
        "rename" -> NameDialog("Rename device", "Rename", "Name", name, { dialog = null }) {
            gateway.renameDevice(id, it)
        }
        "remove" -> ConfirmAction("Remove $name?", "Remove device", { dialog = null }, {
            gateway.removeDevice(id)
            back()
        }) {
            Text(
                "It will disconnect immediately. You can add it again later.",
                style = Type.reading,
                color = look.quiet
            )
        }
    }
}

@Composable
private fun NeedRow(gateway: Gateway, need: JSONObject, isOld: Boolean) {
    val (words, button) = need.str("words") to need.str("button")
    val actions = need.rows("actions")
    var confirmRemove by remember { mutableStateOf<JSONObject?>(null) }
    confirmRemove?.let { pending ->
        AlertDialog(
            onDismissRequest = { confirmRemove = null },
            title = { Text("Remove this device?") },
            text = { Text("It will disconnect immediately. You can add it again later.") },
            confirmButton = {
                TextButton(onClick = {
                    gateway.deviceAction(pending)
                    confirmRemove = null
                }) { Text("Remove", color = LocalLook.current.failed) }
            },
            dismissButton = {
                TextButton(onClick = { confirmRemove = null }) { Text("Cancel") }
            }
        )
    }
    Panel {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            StateMark(need.str("state"))
            Text(words, Modifier.weight(1f), style = Type.control, color = LocalLook.current.text)
            if (button.isNotEmpty()) {
                PlainButton(button, "$button, $words", isOn = !isOld) { gateway.signIn(need.str("sign_in")) }
            } else if (actions.isNotEmpty()) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (action in actions) {
                        val label = action.str("label")
                        PlainButton(label, "$label, $words", isOn = !isOld) {
                            if (action.bool("danger")) confirmRemove = action
                            else gateway.deviceAction(action)
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun Fact(label: String, value: String) {
    val look = LocalLook.current
    Panel(isSlim = true) {
        Row(
            Modifier.fillMaxWidth().padding(vertical = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp, Alignment.End)
        ) {
            Text(label, style = Type.sans(Size.control, FontWeight.Medium), color = look.quiet)
            Text(value, Modifier.weight(1f), style = Type.control, color = look.text, textAlign = TextAlign.End)
        }
    }
}
