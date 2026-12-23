package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject

@Composable
fun SettingsScreen(gateway: Gateway, showSidebar: (() -> Unit)?, initial: String, openThread: (String) -> Unit) {
    var path by rememberSaveable(initial) {
        val pages = when (initial.substringBefore(':')) {
            "settings" -> listOf(initial)
            "profile" -> listOf("settings", "profiles", initial)
            "device" -> listOf("settings", "devices", initial)
            else -> listOf("settings", initial)
        }
        mutableStateOf(pages)
    }
    val pages = rememberSaveableStateHolder()
    val page = path.last()
    val profiles = gateway.state.rows("profiles")
    val devices = gateway.state.rows("devices")
    val device = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"
    fun open(name: String) {
        gateway.trouble = null
        path = path + name
    }
    fun openProfile(id: String) = open("profile:$id")
    fun back() {
        gateway.trouble = null
        if (path.size > 1) {
            pages.removeState(page)
            path = path.dropLast(1)
        }
    }

    BackHandler(path.size > 1, ::back)
    pages.SaveableStateProvider(page) {
        when (page.substringBefore(':')) {
            "usage" -> UsageScreen(gateway, ::back, ::openProfile)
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
            "speech" -> SpeechScreen(gateway, ::back)
            "about" -> AboutScreen(gateway, ::back)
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
    trailing: @Composable () -> Unit = {}
) {
    val look = LocalLook.current
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val margin = ReadingColumn.within(maxWidth).margin
        val inset = margin - (Size.row - Size.iconAlone) / 2
        val start = if (back != null || showSidebar != null) inset else margin
        Row(
            Modifier.fillMaxWidth().height(Size.bar).padding(start = start, end = inset),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (back != null) IconButton("chevron-left", "Back", action = back)
            else if (showSidebar != null) IconButton("panel-left", "Show the sidebar", action = showSidebar)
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
    spacing: Dp = 24.dp,
    trailing: @Composable () -> Unit = {},
    content: @Composable ColumnScope.() -> Unit
) {
    BoxWithConstraints(Modifier.fillMaxSize().background(LocalLook.current.ink)) {
        val margin = ReadingColumn.within(maxWidth).margin
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            SettingsBar(title, back, note, showSidebar, trailing)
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
internal fun SettingsGroup(rows: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.clip(RoundedCornerShape(Rounded.popup)),
        verticalArrangement = Arrangement.spacedBy(2.dp),
        content = rows
    )
}

@Composable
internal fun Setting(
    title: String,
    detail: String = "",
    isFaint: Boolean = false,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    open: () -> Unit
) {
    val look = LocalLook.current
    Box(Modifier.press(action = open)) {
        Panel {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                if (leading != null) Box(Modifier.width(24.dp), contentAlignment = Alignment.Center) { leading() }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(
                        title, style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text,
                        maxLines = 1, overflow = TextOverflow.Ellipsis
                    )
                    if (detail.isNotEmpty()) {
                        Text(
                            detail, Modifier.alpha(if (isFaint) 0.6f else 1f), style = Type.control, color = look.quiet,
                            maxLines = if (leading == null) Int.MAX_VALUE else 1, overflow = TextOverflow.Ellipsis
                        )
                    }
                }
                trailing?.invoke()
                Icon("chevron-left", 14.dp, modifier = Modifier.rotate(180f))
            }
        }
    }
}

@Composable
private fun HubRow(icon: String, title: String, value: String = "", open: () -> Unit) {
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
    SettingsPage("Settings", null, showSidebar = showSidebar) {
        RowGroup("Gateway") {
            HubRow("plug", "Profiles", if (profiles.isEmpty()) "" else profiles.size.toString()) {
                open("profiles")
            }
            HubRow("gauge", "Usage") { open("usage") }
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
        gateway.trouble?.let { FailedLine(it) }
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
            gateway.ask("forget")
        }) {
            Text(
                when (gateway.standing) {
                    "offline" -> "It forgets $name, which can't be reached, so remove this $device there too."
                    "suspended" -> "It forgets $name. This $device is suspended, so remove it there too."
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
    val (computers, clients) = devices.partition { it.bool("gateway") || it.bool("worker") }
    SettingsPage("Devices", back, gateway.state.str("devices_say")) {
        for ((name, group) in listOf("Computers" to computers, "Clients" to clients)) {
            if (group.isEmpty()) continue
            RowGroup(name) {
                for (one in group) {
                    val detail = when {
                        !one.isNull("reason") -> one.str("reason")
                        one.bool("you") -> "This $device"
                        one.bool("gateway") -> "Gateway, ${one.str("state").replaceFirstChar { it.lowercase() }}"
                        else -> one.str("state")
                    }
                    val icon = if (one.bool("you")) "smartphone" else one.str("icon")
                    val isFaint = areOld && !one.bool("you")
                    Setting(one.str("name"), detail, isFaint, leading = { Icon(icon) }, trailing = {
                        if (!one.isNull("mark")) StateMark(one.str("mark"))
                        else if (one.bool("online") && !areOld) Spacer(Modifier.padding(4.dp).size(8.dp).background(look.open, CircleShape))
                    }) { open(one.str("id")) }
                }
            }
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
    val status = if (one?.bool("you") == true) "This $device" else one?.str("state").orEmpty()
    val load = gateway.deviceLoad?.takeIf { it.str("device") == id }
    val areOld = gateway.state.bool("devices_are_old")
    SettingsPage(one?.str("name") ?: "Device", back, if (areOld) gateway.state.str("devices_say") else status) {
        if (one == null) return@SettingsPage
        val needs = one.rows("needs")
        if (needs.isNotEmpty()) SettingsGroup {
            for (need in needs) NeedRow(gateway, need, areOld)
        }
        if (one.bool("worker") && load != null) {
            DeviceLoadSection(load, openThread)
        }
        val role = when {
            one.bool("gateway") && one.bool("worker") -> "Gateway and worker"
            one.bool("gateway") -> "Gateway"
            one.bool("worker") -> "Worker"
            else -> "Client"
        }
        RowGroup("Details") {
            Fact("Status", status)
            Fact("Role", role)
            if (one.str("system").isNotEmpty()) Fact("System", one.str("system"))
            if (one.str("graphics").isNotEmpty()) Fact("Graphics", one.str("graphics"))
            if (one.str("release").isNotEmpty()) Fact("Version", one.str("release"))
        }
        val agents = one.rows("agent_facts")
        if (agents.isNotEmpty()) RowGroup("Agents") {
            for (agent in agents) Fact(agent.str("name"), agent.str("says"))
        }
        val tags = one.strings("tags")
        if (tags.isNotEmpty()) RowGroup("Tags") {
            for (tag in tags) Panel { Text(tag, style = Type.code, color = LocalLook.current.text) }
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
private fun Fact(label: String, value: String) {
    val look = LocalLook.current
    Panel {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(label, style = Type.sans(Size.control, FontWeight.Medium), color = look.quiet)
            Spacer(Modifier.weight(1f))
            Text(value, style = Type.control, color = look.text, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
        }
    }
}

@Composable
private fun AboutScreen(gateway: Gateway, back: () -> Unit) {
    SettingsPage("About meh", back) {
        SettingsGroup {
            Fact("Version", "${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            Fact("Gateway", gateway.name.ifEmpty { "Not paired" })
        }
        SettingsGroup {
            Panel {
                Text(
                    "The app keeps no conversations, only its key and where your gateway is.",
                    style = Type.control, color = LocalLook.current.quiet
                )
            }
        }
    }
}
