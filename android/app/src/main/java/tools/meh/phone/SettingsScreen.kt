package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun SettingsScreen(gateway: Gateway, showSidebar: (() -> Unit)?, initial: String, openThread: (String) -> Unit) {
    var path by rememberSaveable(initial) {
        val pages = when (initial.substringBefore(':')) {
            "settings" -> listOf(initial)
            "profile" -> listOf("settings", "profiles", initial)
            "device" -> listOf("settings", "devices", initial)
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
internal fun HubRow(icon: String, title: String, value: String = "", open: () -> Unit) {
    val look = LocalLook.current
    Setting(title, leading = { Icon(icon) }, trailing = {
        if (value.isNotEmpty()) Text(value, style = Type.control, color = look.quiet)
    }, open = open)
}

@Composable
private fun Settings(gateway: Gateway, device: String, showSidebar: (() -> Unit)?, open: (String) -> Unit) {
    val look = LocalLook.current
    val profiles = gateway.state.rows("profiles")
    var unpairing by remember { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<String?>(null) }
    DisposableEffect(Unit) {
        gateway.lock.trouble = null
        onDispose { gateway.lock.trouble = null }
    }
    SettingsPage("Settings", null, showSidebar = showSidebar, backToThreads = true) {
        RowGroup("Gateway") {
            HubRow("plug", "Profiles", if (profiles.isEmpty()) "" else profiles.size.toString()) {
                open("profiles")
            }
            HubRow("laptop", "Devices", gateway.state.str("devices_say")) { open("devices") }
        }
        RowGroup("This $device") {
            Setting("Theme", leading = { ThemeMark(gateway.theme) }, trailing = {
                Text(gateway.theme.label, style = Type.control, color = look.quiet)
            }) { open("themes") }
            HubRow("mic", "Speech to text", gateway.speech.summary) { open("speech") }
            if (gateway.lock.canChange) LockRow(gateway)
        }
        SettingsGroup {
            HubRow("meh-face", "About meh", BuildConfig.VERSION_NAME) { open("about") }
        }
        (trouble ?: gateway.lock.trouble)?.let { FailedLine(it) }
        SettingsGroup {
            Box(Modifier.press { unpairing = true }) {
                Panel {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                        Box(Modifier.width(24.dp), contentAlignment = Alignment.Center) { Icon("unplug", color = look.failed) }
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
    val areOld = gateway.state.bool("devices_are_old")
    val (computers, clients) = devices.partition { it.bool("gateway") || it.bool("worker") }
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
        if (computers.isNotEmpty()) SettingsGroup { for (one in computers) row(one) }
        if (clients.isNotEmpty()) RowGroup("Clients") { for (one in clients) row(one) }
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
    LaunchedEffect(id) {
        if (id.isEmpty()) return@LaunchedEffect
        while (true) {
            gateway.ask("device_load", "device" to id)
            delay(60_000)
        }
    }
    DisposableEffect(id) {
        onDispose { gateway.ask("device_load", "device" to JSONObject.NULL) }
    }
    val state = one?.str("state").orEmpty()
    val status = when {
        one?.bool("you") == true -> "This $device"
        one?.bool("gateway") == true -> "Gateway, ${state.replaceFirstChar { it.lowercase() }}"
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
    SettingsPage(one?.str("name") ?: "Device", back, note) {
        if (one == null) return@SettingsPage
        val needs = one.rows("needs")
        if (needs.isNotEmpty()) SettingsGroup {
            for (need in needs) NeedRow(gateway, need, areOld)
        }
        if (one.bool("worker") && load != null) {
            DeviceLoadSection(load, openThread)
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
}

@Composable
private fun NeedRow(gateway: Gateway, need: JSONObject, isOld: Boolean) {
    val (words, button) = need.str("words") to need.str("button")
    Panel {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            StateMark(need.str("state"))
            Text(words, Modifier.weight(1f), style = Type.control, color = LocalLook.current.text)
            if (button.isNotEmpty()) {
                PlainButton(button, "$button, $words", isOn = !isOld) { gateway.signIn(need.str("sign_in")) }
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
