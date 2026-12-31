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
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@OptIn(ExperimentalLayoutApi::class)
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
    val group = form.str("group").ifEmpty { null }
    val groupLabel = form.str("group_label")
    val groups = form.strings("groups")
    val showGroup = form.bool("show_group")
    val groupLocked = form.bool("group_locked")
    val linkedProjects = form.rows("linked_projects")
    val briefPlaceholder = form.str("brief_placeholder")
    val showBrief = form.bool("show_brief")
    val promoteNote = form.str("promote_note").ifEmpty { null }
    val runsDirectlyOn = form.str("runs_directly_on")
    val canSubmit = form.bool("can_submit")
    val submitting = form.bool("submitting")
    val error = form.str("error").ifEmpty { null }
    val submitLabel = form.str("submit_label").ifEmpty { "Create space" }

    var name by remember(sessionId) { mutableStateOf(form.str("name")) }
    var brief by remember(sessionId) { mutableStateOf(form.str("brief")) }
    var deviceMenu by remember(sessionId) { mutableStateOf(false) }
    var groupMenu by remember(sessionId) { mutableStateOf(false) }
    val nameFocus = remember { FocusRequester() }
    val briefFocus = remember { FocusRequester() }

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
                            .background(look.raise2, RoundedCornerShape(Rounded.control))
                            .padding(12.dp)
                            .focusRequester(nameFocus)
                            .semantics { contentDescription = "Name" },
                        enabled = !submitting,
                        singleLine = true,
                        textStyle = Type.control.copy(color = look.text),
                        cursorBrush = SolidColor(look.text),
                        keyboardOptions = KeyboardOptions(
                            capitalization = KeyboardCapitalization.Sentences,
                            imeAction = if (showBrief) ImeAction.Next else ImeAction.Done
                        ),
                        keyboardActions = KeyboardActions(
                            onNext = { if (showBrief) briefFocus.requestFocus() },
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
                        Box {
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = Size.row)
                                    .press(!submitting) { deviceMenu = true }
                                    .background(look.raise2, RoundedCornerShape(Rounded.control))
                                    .padding(horizontal = 12.dp)
                                    .semantics { contentDescription = "Device, ${deviceName ?: "none"}" },
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                if (deviceIcon != null) {
                                    Icon(deviceIcon, Size.icon, look.quiet)
                                }
                                Text(
                                    deviceName ?: "Pick a device",
                                    Modifier.weight(1f),
                                    style = Type.control,
                                    color = look.text,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Icon("chevron-down", 14.dp, look.quiet)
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
                        } else {
                            Box {
                                Row(
                                    Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = Size.row)
                                        .press(!submitting) { groupMenu = true }
                                        .background(look.raise2, RoundedCornerShape(Rounded.control))
                                        .padding(horizontal = 12.dp)
                                        .semantics { contentDescription = "Group, $groupLabel" },
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                                ) {
                                    Text(
                                        groupLabel,
                                        Modifier.weight(1f),
                                        style = Type.control,
                                        color = look.text,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                    Icon("chevron-down", 14.dp, look.quiet)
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
                if (linkedProjects.isNotEmpty()) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Linked projects", style = Type.note, color = look.quiet)
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            for (project in linkedProjects) {
                                val id = project.str("id")
                                val projectName = project.str("name")
                                val isSelected = project.bool("selected")
                                Row(
                                    Modifier
                                        .heightIn(min = 38.dp)
                                        .press(!submitting) {
                                            gateway.updateSpaceForm(toggleProject = id)
                                        }
                                        .background(
                                            if (isSelected) look.text else look.raise2,
                                            RoundedCornerShape(Rounded.control)
                                        )
                                        .padding(horizontal = 12.dp)
                                        .semantics { selected = isSelected },
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                                ) {
                                    if (isSelected) {
                                        Icon("check", 13.dp, look.ink)
                                    }
                                    project.obj("project_icon")?.let { icon ->
                                        ProjectIconView(icon, 16.dp, onInverted = isSelected)
                                    }
                                    Text(
                                        projectName,
                                        style = Type.sans(
                                            Size.control,
                                            if (isSelected) FontWeight.Medium else FontWeight.Normal
                                        ),
                                        color = if (isSelected) look.ink else look.text,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                }
                            }
                        }
                    }
                }
                if (showBrief) {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text("Brief", style = Type.note, color = look.quiet)
                        BasicTextField(
                            value = brief,
                            onValueChange = { next ->
                                brief = next
                                gateway.updateSpaceForm(brief = next)
                            },
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(look.raise2, RoundedCornerShape(Rounded.control))
                                .padding(12.dp)
                                .focusRequester(briefFocus)
                                .semantics { contentDescription = "Brief" },
                            enabled = !submitting,
                            minLines = 4,
                            maxLines = 8,
                            textStyle = Type.control.copy(color = look.text),
                            cursorBrush = SolidColor(look.text),
                            keyboardOptions = KeyboardOptions(
                                capitalization = KeyboardCapitalization.Sentences
                            ),
                            decorationBox = { field ->
                                Box {
                                    if (brief.isEmpty()) {
                                        Text(briefPlaceholder, style = Type.control, color = look.quiet)
                                    }
                                    field()
                                }
                            }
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
                            if (canSubmit) look.text else look.raise3,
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
}
