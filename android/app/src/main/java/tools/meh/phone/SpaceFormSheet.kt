package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private enum class SpaceFormPicker { Projects, Devices, Groups }

@Composable
fun SpaceFormSheet(gateway: Gateway, form: JSONObject) {
    val look = LocalLook.current
    val sessionId = form.optLong("id")
    val mode = form.str("mode")
    val title = form.str("title")
    val namePlaceholder = form.str("name_placeholder")
    val device = form.str("device").ifEmpty { null }
    val deviceName = form.str("device_name").ifEmpty { null }
    val deviceIcon = form.str("device_icon").ifEmpty { null }
    val devices = form.rows("devices")
    val canPickDevice = form.bool("can_pick_device")
    val searchDevices = form.bool("search_devices")
    val group = form.str("group").ifEmpty { null }
    val groupLabel = form.str("group_label")
    val groups = form.strings("groups")
    val showGroup = form.bool("show_group")
    val groupLocked = form.bool("group_locked")
    val searchGroups = form.bool("search_groups")
    val linkedProjects = form.rows("linked_projects")
    val linkedProjectsLabel = form.str("linked_projects_label").ifEmpty { "Link projects" }
    val searchLinkedProjects = form.bool("search_linked_projects")
    val promoteNote = form.str("promote_note").ifEmpty { null }
    val runsDirectlyOn = form.str("runs_directly_on")
    val canSubmit = form.bool("can_submit")
    val submitting = form.bool("submitting")
    val error = form.str("error").ifEmpty { null }
    val submitLabel = form.str("submit_label").ifEmpty { "Create space" }

    var name by remember(sessionId) { mutableStateOf(form.str("name")) }
    var deviceMenu by remember(sessionId) { mutableStateOf(false) }
    var groupMenu by remember(sessionId) { mutableStateOf(false) }
    var activePicker by remember(sessionId) { mutableStateOf<SpaceFormPicker?>(null) }
    val nameFocus = remember { FocusRequester() }

    val projectItems = remember(linkedProjects) {
        linkedProjects.map { project ->
            PickerItem(
                id = project.str("id"),
                name = project.str("name"),
                selected = project.bool("selected"),
                projectIcon = project.typedOrNull<ProjectIcon>("project_icon")
            )
        }
    }

    LaunchedEffect(canPickDevice, showGroup, groupLocked, projectItems.isEmpty()) {
        if (activePicker == SpaceFormPicker.Devices && !canPickDevice) {
            activePicker = null
        } else if (activePicker == SpaceFormPicker.Groups && (groupLocked || !showGroup)) {
            activePicker = null
        } else if (activePicker == SpaceFormPicker.Projects && projectItems.isEmpty()) {
            activePicker = null
        }
    }

    LaunchedEffect(sessionId) {
        if (mode == "create" && gateway.shot == null) {
            withFrameNanos {}
            nameFocus.requestFocus()
        }
    }

    Sheet(dismiss = { gateway.closeSpaceForm() }, large = true) {
        Row(
            Modifier.fillMaxWidth().height(Size.bar.grown),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Box(
                Modifier
                    .widthIn(min = 80.dp)
                    .heightIn(min = Size.row)
                    .press { gateway.closeSpaceForm() }
                    .padding(horizontal = 16.dp),
                Alignment.Center
            ) {
                Text("Cancel", style = Type.control, color = look.text, maxLines = 1)
            }
            Text(
                title,
                Modifier.weight(1f).semantics { heading() },
                style = Type.barTitle,
                color = look.text,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Spacer(Modifier.width(80.dp))
        }
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier
                    .widthIn(max = 440.dp)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .imePadding()
                    .navigationBarsPadding()
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp)
            ) {
                if (promoteNote != null) {
                    Text(promoteNote, style = Type.control, color = look.quiet)
                }
                if (error != null) {
                    FailedLine(error)
                }
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("Name", style = Type.note, color = look.quiet)
                    BasicTextField(
                        value = name,
                        onValueChange = { next ->
                            name = next
                            gateway.updateSpaceForm(name = next)
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .typingGround()
                            .padding(12.dp)
                            .focusRequester(nameFocus)
                            .semantics { contentDescription = "Name" },
                        enabled = !submitting,
                        singleLine = true,
                        textStyle = Type.control.copy(color = look.text),
                        cursorBrush = SolidColor(look.text),
                        keyboardOptions = KeyboardOptions(
                            capitalization = KeyboardCapitalization.Sentences,
                            imeAction = ImeAction.Done
                        ),
                        keyboardActions = KeyboardActions(
                            onDone = { if (canSubmit) gateway.createSpace() }
                        ),
                        decorationBox = { field ->
                            Box {
                                if (name.isEmpty()) {
                                    Text(namePlaceholder, style = Type.control, color = look.quiet)
                                }
                                field()
                            }
                        }
                    )
                }
                if (canPickDevice) {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text("Device", style = Type.note, color = look.quiet)
                        if (searchDevices) {
                            PickerField(
                                label = "Device",
                                text = deviceName ?: "Pick a device",
                                iconName = deviceIcon,
                                disabled = submitting
                            ) {
                                activePicker = SpaceFormPicker.Devices
                            }
                        } else {
                            Box {
                                PickerField(
                                    label = "Device",
                                    text = deviceName ?: "Pick a device",
                                    iconName = deviceIcon,
                                    disabled = submitting
                                ) {
                                    deviceMenu = true
                                }
                                Menu(deviceMenu, { deviceMenu = false }) {
                                    for (item in devices) {
                                        val id = item.str("id")
                                        MenuChoice(
                                            name = item.str("name"),
                                            isOn = id == device,
                                            icon = { Icon(item.str("icon"), 16.dp) }
                                        ) {
                                            deviceMenu = false
                                            gateway.updateSpaceForm(device = id)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if (showGroup) {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text("Group", style = Type.note, color = look.quiet)
                        if (groupLocked) {
                            Box(
                                Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = Size.row)
                                    .background(look.raise, RoundedCornerShape(Rounded.control))
                                    .padding(horizontal = 12.dp),
                                contentAlignment = Alignment.CenterStart
                            ) {
                                Text(groupLabel, style = Type.control, color = look.quiet)
                            }
                        } else if (searchGroups) {
                            PickerField(
                                label = "Group",
                                text = groupLabel,
                                disabled = submitting
                            ) {
                                activePicker = SpaceFormPicker.Groups
                            }
                        } else {
                            Box {
                                PickerField(
                                    label = "Group",
                                    text = groupLabel,
                                    disabled = submitting
                                ) {
                                    groupMenu = true
                                }
                                Menu(groupMenu, { groupMenu = false }) {
                                    MenuChoice("No group", isOn = group == null) {
                                        groupMenu = false
                                        gateway.updateSpaceForm(setGroup = true, group = null)
                                    }
                                    for (item in groups) {
                                        MenuChoice(item, isOn = item == group) {
                                            groupMenu = false
                                            gateway.updateSpaceForm(setGroup = true, group = item)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if (projectItems.isNotEmpty()) {
                    val selectedProjects = projectItems.filter { it.selected }
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Linked projects", style = Type.note, color = look.quiet)
                        PickerField(
                            label = "Linked projects",
                            text = linkedProjectsLabel,
                            disabled = submitting
                        ) {
                            activePicker = SpaceFormPicker.Projects
                        }
                        RemovableChips(
                            items = selectedProjects,
                            removePrefix = "Unlink",
                            moreLabel = "linked projects",
                            disabled = submitting,
                            onRemove = { gateway.updateSpaceForm(toggleProject = it) },
                            onMore = { activePicker = SpaceFormPicker.Projects }
                        )
                    }
                }
                Text(runsDirectlyOn, style = Type.note, color = look.quiet)
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = Size.row)
                        .press(canSubmit) { gateway.createSpace() }
                        .background(
                            if (canSubmit) look.main else look.button,
                            RoundedCornerShape(Rounded.control)
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)
                ) {
                    if (submitting) {
                        CircularProgressIndicator(
                            Modifier.size(Size.icon),
                            look.faint,
                            2.dp,
                            trackColor = Color.Transparent
                        )
                    }
                    Text(
                        submitLabel,
                        style = Type.sans(Size.control, FontWeight.SemiBold),
                        color = if (canSubmit) look.ink else look.faint
                    )
                }
            }
        }
    }
    when (activePicker) {
        SpaceFormPicker.Projects -> PickerSheet(
            title = "Linked projects",
            searchPlaceholder = "Search projects",
            items = projectItems,
            showsSearch = searchLinkedProjects,
            multiSelect = true,
            disabled = submitting,
            onSelect = { gateway.updateSpaceForm(toggleProject = it) },
            done = { activePicker = null }
        )
        SpaceFormPicker.Devices -> PickerSheet(
            title = "Device",
            searchPlaceholder = "Search devices",
            items = devices.map {
                val id = it.str("id")
                PickerItem(
                    id = id,
                    name = it.str("name"),
                    selected = id == device,
                    iconName = it.str("icon").ifEmpty { null }
                )
            },
            showsSearch = searchDevices,
            multiSelect = false,
            disabled = submitting,
            onSelect = { gateway.updateSpaceForm(device = it) },
            done = { activePicker = null }
        )
        SpaceFormPicker.Groups -> PickerSheet(
            title = "Group",
            searchPlaceholder = "Search groups",
            items = listOf(PickerItem(id = "", name = "No group", selected = group == null)) +
                groups.map { PickerItem(id = it, name = it, selected = it == group) },
            showsSearch = searchGroups,
            multiSelect = false,
            disabled = submitting,
            onSelect = { next ->
                gateway.updateSpaceForm(setGroup = true, group = next.ifEmpty { null })
            },
            done = { activePicker = null }
        )
        null -> {}
    }
}
