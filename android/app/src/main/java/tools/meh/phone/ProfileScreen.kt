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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import org.json.JSONObject

internal val Gateway.manages: Boolean get() = state.bool("manages")

internal val Gateway.onlineWorkers: List<JSONObject>
    get() = state.rows("devices").filter { it.bool("worker") && it.bool("online") }
        .sortedWith(compareBy({ !it.bool("gateway") }, { it.str("name").lowercase() }))

@Composable
internal fun ProfilesScreen(gateway: Gateway, back: () -> Unit, open: (String) -> Unit) {
    val profiles = gateway.state.rows("profiles")
    val look = LocalLook.current
    var adding by rememberSaveable { mutableStateOf(false) }
    SettingsPage("Profiles", back, trailing = {
        when {
            !gateway.manages -> {}
            gateway.onlineWorkers.isNotEmpty() -> IconButton("plus", "Add profile") { adding = true }
            else -> Box(Modifier.size(Size.row), Alignment.Center) { Icon("plus", Size.iconAlone, look.faint) }
        }
    }) {
        if (profiles.isEmpty()) {
            NoProfiles(gateway, "A profile is a plan or a key, and the agents that use it.", open)
        } else SettingsGroup {
            for (profile in profiles) {
                Setting(
                    profile.str("name"), profile.str("account"),
                    leading = { Icon(profile.str("icon"), 22.dp, look.code) },
                    trailing = {
                        if (!profile.isNull("group")) {
                            Text(
                                profile.str("group"),
                                Modifier.background(look.raise2, RoundedCornerShape(Rounded.control))
                                    .padding(horizontal = 8.dp, vertical = 3.dp),
                                style = Type.note, color = look.quiet
                            )
                        }
                        if (profile.bool("needs_you")) StateMark("needs_you")
                        else if (profile.bool("has_update")) Icon("arrow-up", 14.dp, look.quiet)
                    }
                ) { open(profile.str("id")) }
            }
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
internal fun ProfileScreen(gateway: Gateway, profile: JSONObject?, back: () -> Unit) {
    if (profile == null) {
        SettingsPage("Profile", back) {}
        return
    }
    val look = LocalLook.current
    val id = profile.str("id")
    val name = profile.str("name")
    val needs = profile.str("sign_in_on")
    val key = profile.str("key").ifEmpty { null }
    var signingIn by rememberSaveable(id) { mutableStateOf<String?>(null) }
    var dialog by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }
    var updatingAgent by rememberSaveable(id) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun group(value: String?) {
        gateway.ask("group_profile", "profile" to id, "group" to value)
    }

    SettingsPage(name, back, profile.str("account"), spacing = 28.dp, trailing = {
        if (gateway.manages) Box {
            IconButton("ellipsis", "More") { menu = true }
            Menu(menu, { menu = false }, 192.dp) {
                MenuChoice("Rename") {
                    menu = false
                    dialog = "rename"
                }
                if (key != null) {
                    MenuChoice("Replace key…") {
                        menu = false
                        signingIn = ""
                    }
                }
                if (profile.bool("can_sign_in_again")) {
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
        if (!profile.isNull("needs")) {
            SettingsGroup {
                Panel {
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        StateMark("needs_you")
                        Text(profile.str("needs"), Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                        if (!profile.isNull("sign_in_button")) {
                            PlainButton(profile.str("sign_in_button")) { signingIn = needs }
                        }
                    }
                }
            }
        }
        val devices = profile.rows("devices")
        if (devices.isNotEmpty()) {
            RowGroup("Devices") {
                for (device in devices) {
                    Panel {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(14.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Box(Modifier.width(20.dp), Alignment.Center) { Icon(device.str("icon")) }
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                                Text(device.str("name"), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                                Text(device.str("detail"), style = Type.control, color = look.quiet)
                            }
                            if (device.bool("signed_in")) Icon("check", color = look.open)
                            else if (device.bool("can_sign_in")) PlainButton("Sign in") { signingIn = device.str("id") }
                        }
                    }
                }
            }
        }
        if (key != null) KeySections(gateway, key, name)
        if (gateway.manages) GroupPicker(gateway, profile.str("group"), { dialog = "group" }, ::group)
        if (!profile.isNull("limits_about")) {
            RowGroup("Limits") {
                Panel { Text(profile.str("limits_about"), style = Type.control, color = look.quiet) }
            }
        }
        profile.obj("agent_update")?.let { update ->
            val act = update.str("act")
            val behind = update.rows("behind")
            RowGroup(update.str("name")) {
                Panel {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(update.str("title"), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                            val checked = update.str("checked")
                            if (checked.isNotEmpty()) Text(checked, style = Type.control, color = look.quiet)
                        }
                        if (act.isNotEmpty()) {
                            val label = if (updatingAgent) {
                                if (act == "update") "Updating…" else "Checking…"
                            } else {
                                if (act == "update") "Update now" else "Check now"
                            }
                            PlainButton(label) {
                                if (!updatingAgent) {
                                    updatingAgent = true
                                    gateway.trouble = null
                                    val ask = if (act == "update") "update_agent" else "check_agent"
                                    scope.launch {
                                        try {
                                            gateway.request(json("ask" to ask, "harness" to profile.str("harness")))
                                        } catch (error: Exception) {
                                            gateway.trouble = error.message ?: "Couldn't reach your gateway."
                                        } finally {
                                            updatingAgent = false
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                for (row in behind) {
                    Panel {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                                Text(row.str("name"), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                                val words = row.str("words")
                                if (words.isNotEmpty()) {
                                    Text(words, style = Type.control, color = if (row.bool("went_wrong")) look.failed else look.quiet)
                                }
                            }
                            val version = row.str("version")
                            if (version.isNotEmpty()) Text(version, style = Type.code, color = look.quiet)
                        }
                    }
                }
            }
        }
        gateway.trouble?.let { FailedLine(it) }
    }
    when (dialog) {
        "rename" -> NameDialog("Rename profile", "Rename", "Name", name, { dialog = null }) {
            gateway.ask("rename_profile", "profile" to id, "name" to it)
        }
        "group" -> NameDialog("New group", "Save", "Group name", "", { dialog = null }, ::group)
        "remove" -> ConfirmAction("Remove $name?", "Remove profile", { dialog = null }, {
            gateway.ask("remove_profile", "profile" to id)
            back()
        }) {
            Text(profile.str("remove_summary"), style = Type.reading, color = look.quiet)
        }
    }
    signingIn?.let { device ->
        AddProfileSheet(gateway, profile, device.ifBlank { null }, { signingIn = null })
    }
}

@Composable
internal fun GroupPicker(gateway: Gateway, chosen: String, new: (() -> Unit)? = null, choose: (String?) -> Unit) {
    val look = LocalLook.current
    RowGroup("Group") {
        Panel {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Text("Group", Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                MenuButton(chosen.ifEmpty { "None" }) { close ->
                    MenuChoice("None", isOn = chosen.isEmpty()) {
                        close()
                        choose(null)
                    }
                    for (group in gateway.state.strings("groups")) {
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
internal fun ProfileField(
    label: String, prompt: String, text: String, secret: Boolean = false, focused: Boolean = false, change: (String) -> Unit
) {
    val look = LocalLook.current
    val focus = remember { FocusRequester() }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, style = Type.sans(Size.note, FontWeight.SemiBold), color = look.quiet)
        BasicTextField(
            text, change,
            Modifier.fillMaxWidth().height(Size.row).background(look.raise2, RoundedCornerShape(Rounded.control))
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
