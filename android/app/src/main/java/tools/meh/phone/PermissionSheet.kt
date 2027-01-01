package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

@Composable
fun PermissionSheet(gateway: Gateway, sheet: JSONObject) {
    val look = LocalLook.current
    val sessionId = sheet.optLong("id")
    val mode = sheet.str("mode")
    val title = sheet.str("title")
    val subtitle = sheet.str("subtitle")
    val asker = sheet.str("asker").ifEmpty { null }
    val caution = sheet.str("caution").ifEmpty { null }
    val trouble = sheet.str("trouble").ifEmpty { null }
    val over = sheet.str("over").ifEmpty { null }
    val loading = sheet.bool("loading")
    val busy = sheet.bool("busy")
    val retryable = sheet.bool("retryable")
    val button = sheet.str("button").ifEmpty { "Allow" }
    val canApprove = sheet.bool("can_approve")
    val canDecline = sheet.bool("can_decline")
    val connectKey = sheet.obj("connect_key")
    val signInProgress = sheet.str("sign_in_progress").ifEmpty { null }

    var header by remember(sessionId) { mutableStateOf(connectKey?.str("header_default").orEmpty()) }
    var secret by remember(sessionId) { mutableStateOf("") }
    var readingSkill by remember(sessionId) { mutableStateOf<JSONObject?>(null) }

    LaunchedEffect(over, loading) {
        if (over != null || loading) readingSkill = null
    }

    val barTitle = when {
        readingSkill != null -> readingSkill!!.str("name")
        mode == "connect_key" -> connectKey?.str("bar_title").orEmpty().ifEmpty { "Add a key" }
        mode == "connect_sign_in" -> "Sign in"
        else -> "Review"
    }

    Sheet(dismiss = {
        if (readingSkill != null) readingSkill = null
        else gateway.closePermissionSheet()
    }, large = true) {
        BackHandler(readingSkill != null) { readingSkill = null }
        Column(Modifier.fillMaxHeight(0.9f), horizontalAlignment = Alignment.CenterHorizontally) {
            Row(
                Modifier.fillMaxWidth().height(Size.bar.grown),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(
                    Modifier.width(80.dp).height(Size.row).press {
                        if (readingSkill != null) readingSkill = null
                        else gateway.closePermissionSheet()
                    },
                    Alignment.Center
                ) {
                    Text(
                        if (readingSkill != null) "Back" else "Cancel",
                        style = Type.control,
                        color = look.text
                    )
                }
                Text(
                    barTitle,
                    Modifier.weight(1f).semantics { heading() },
                    style = Type.barTitle,
                    color = look.text,
                    textAlign = TextAlign.Center,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Spacer(Modifier.width(80.dp))
            }

            val currentSkill = readingSkill
            if (currentSkill != null) {
                RequestedSkillReader(gateway, currentSkill, Modifier.weight(1f).widthIn(max = 440.dp))
            } else {
                Column(
                    Modifier
                        .weight(1f)
                        .widthIn(max = 440.dp)
                        .fillMaxWidth()
                        .verticalScroll(rememberScrollState())
                        .imePadding()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp)
                ) {
                    val auto = sheet.obj("automation")
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        val kicker = auto?.str("kicker").orEmpty()
                        if (kicker.isNotEmpty()) {
                            Text(kicker, style = Type.note, color = look.quiet)
                        }
                        Text(title, Modifier.semantics { heading() }, style = Type.heading, color = look.text)
                        if (asker != null) {
                            Text(asker, style = Type.control, color = look.quiet)
                        }
                        if (subtitle.isNotEmpty()) {
                            Text(subtitle, style = Type.control, color = look.quiet)
                        }
                    }

                    if (caution != null) WarningLine(caution)
                    if (trouble != null) FailedLine(trouble)

                    when {
                        over != null -> {
                            Text(over, style = Type.control, color = look.quiet)
                        }
                        loading -> {
                            Waiting("Loading")
                        }
                        mode == "connect_key" && connectKey != null -> {
                            val fixedHeader = connectKey.bool("fixed_header")
                            val keyLabel = connectKey.str("key_label").ifEmpty { "Key" }
                            val headerLabel = connectKey.str("header_label")
                            if (!fixedHeader) {
                                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                    Text(headerLabel, style = Type.note, color = look.quiet)
                                    BasicTextField(
                                        value = header,
                                        onValueChange = { header = it },
                                        enabled = !busy,
                                        singleLine = true,
                                        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                                        textStyle = Type.control.copy(color = look.text),
                                        cursorBrush = SolidColor(look.text),
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .typingGround()
                                            .padding(12.dp)
                                            .semantics { contentDescription = headerLabel },
                                        decorationBox = { inner ->
                                            if (header.isEmpty()) {
                                                Text(connectKey.str("header_hint"), style = Type.control, color = look.quiet)
                                            }
                                            inner()
                                        }
                                    )
                                }
                            }
                            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                Text(keyLabel, style = Type.note, color = look.quiet)
                                BasicTextField(
                                    value = secret,
                                    onValueChange = { secret = it },
                                    enabled = !busy,
                                    singleLine = true,
                                    keyboardOptions = KeyboardOptions(
                                        keyboardType = KeyboardType.Password, autoCorrectEnabled = false
                                    ),
                                    visualTransformation = PasswordVisualTransformation(),
                                    textStyle = Type.control.copy(color = look.text),
                                    cursorBrush = SolidColor(look.text),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .typingGround()
                                        .padding(12.dp)
                                        .semantics { contentDescription = keyLabel },
                                    decorationBox = { inner ->
                                        if (secret.isEmpty()) {
                                            Text("Paste API key", style = Type.control, color = look.quiet)
                                        }
                                        inner()
                                    }
                                )
                            }
                        }
                        mode == "connect_sign_in" -> {
                            if (signInProgress != null) {
                                Waiting(signInProgress)
                            }
                        }
                        else -> {
                            ReviewContent(gateway, sheet, busy) { skill -> readingSkill = skill }
                        }
                    }
                }

                Row(
                    Modifier
                        .widthIn(max = 440.dp)
                        .fillMaxWidth()
                        .navigationBarsPadding()
                        .padding(16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    if (over != null) {
                        SubmitButton("Done", enabled = true, Modifier.weight(1f)) {
                            gateway.closePermissionSheet()
                        }
                    } else if (mode == "connect_key" && connectKey != null) {
                        val fixedHeader = connectKey.bool("fixed_header")
                        val keyReady = (fixedHeader || header.trim().isNotEmpty()) && secret.trim().isNotEmpty()
                        SubmitButton(button, enabled = keyReady && !busy, Modifier.weight(1f)) {
                            gateway.submitConnectorKey(header, secret)
                        }
                    } else if (mode == "connect_sign_in") {
                        SubmitButton(button, enabled = canApprove && !busy, Modifier.weight(1f)) {
                            gateway.startConnectSignIn()
                        }
                    } else {
                        if (canDecline) {
                            PlainButton("Not now", isOn = !busy) { gateway.declinePermissionSheet() }
                        }
                        SubmitButton(button, enabled = canApprove && !busy, Modifier.weight(1f)) {
                            if (retryable) gateway.retryPermissionSheet()
                            else gateway.approvePermissionSheet()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ReviewContent(
    gateway: Gateway,
    sheet: JSONObject,
    busy: Boolean,
    onReadSkill: (JSONObject) -> Unit
) {
    val look = LocalLook.current
    val extensions = sheet.rows("extensions")
    for (ext in extensions) {
        val extName = ext.str("name")
        val brings = ext.rows("brings")
        val may = ext.rows("may")
        val runs = ext.str("runs")
        if (extName.isNotEmpty()) {
            RowGroup(extName) {
                for (line in brings) PermissionLineRow(line)
                for (line in may) PermissionLineRow(line)
                if (runs.isNotEmpty()) RunsRow(runs)
            }
        } else {
            if (brings.isNotEmpty()) {
                RowGroup("Includes") {
                    for (line in brings) PermissionLineRow(line)
                }
            }
            if (may.isNotEmpty() || runs.isNotEmpty()) {
                RowGroup("Permissions") {
                    for (line in may) PermissionLineRow(line)
                    if (runs.isNotEmpty()) RunsRow(runs)
                }
            }
        }
    }

    val source = sheet.obj("source")
    if (source != null) {
        val srcTitle = source.str("title")
        val url = source.str("url")
        if (srcTitle.isNotEmpty()) {
            RowGroup("Source") {
                val clickModifier = if (url.isNotEmpty()) {
                    Modifier.press { gateway.ask("open_link", "url" to url) }
                } else {
                    Modifier
                }
                Box(clickModifier) {
                    Panel {
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(srcTitle, style = Type.control, color = look.text)
                                val detail = source.str("detail")
                                if (detail.isNotEmpty()) {
                                    Text(detail, style = Type.note, color = look.quiet)
                                }
                            }
                            if (url.isNotEmpty()) Icon("external-link", 15.dp, look.quiet)
                        }
                    }
                }
            }
        }
    }

    val skills = sheet.rows("skills")
    if (skills.isNotEmpty()) {
        RowGroup("Skills") {
            for (skill in skills) {
                val id = skill.str("id")
                val name = skill.str("name")
                val about = skill.str("about")
                val contents = skill.str("contents")
                val checked = skill.bool("checked")
                Panel {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Box(
                            Modifier
                                .size(Size.row)
                                .then(if (!busy) Modifier.press { gateway.togglePermissionSkill(id) } else Modifier)
                                .clearAndSetSemantics {
                                    contentDescription = "Include $name"
                                    role = Role.Checkbox
                                    toggleableState = ToggleableState(checked)
                                    stateDescription = if (checked) "On" else "Off"
                                },
                            contentAlignment = Alignment.Center
                        ) {
                            Box(
                                Modifier
                                    .size(22.dp)
                                    .clip(RoundedCornerShape(Rounded.small))
                                    .background(if (checked) look.main else look.ink.copy(alpha = 0f))
                                    .border(1.5.dp, if (checked) look.main else look.line, RoundedCornerShape(Rounded.small)),
                                contentAlignment = Alignment.Center
                            ) {
                                if (checked) Icon("check", 14.dp, look.ink)
                            }
                        }
                        Row(
                            Modifier
                                .weight(1f)
                                .heightIn(min = Size.row)
                                .press { onReadSkill(skill) },
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Text(name, style = Type.control, color = look.text)
                                    if (contents.isNotEmpty()) {
                                        Text(contents, style = Type.note, color = look.quiet)
                                    }
                                }
                                if (about.isNotEmpty()) {
                                    Text(about, style = Type.note, color = look.quiet, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                }
                            }
                            Icon("chevron-right", 15.dp, look.quiet)
                        }
                    }
                }
            }
        }
    }

    val auto = sheet.obj("automation")
    if (auto != null) {
        val facts = auto.rows("facts")
        if (facts.isNotEmpty()) {
            RowGroup("Details") {
                for (fact in facts) {
                    Fact(fact.str("label"), fact.str("value"))
                }
            }
        }
        val prompt = auto.str("prompt")
        if (prompt.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("Prompt", Modifier.padding(horizontal = 4.dp), style = Type.note, color = look.quiet)
                SelectionContainer {
                    Text(
                        prompt,
                        Modifier
                            .fillMaxWidth()
                            .background(look.raise2, RoundedCornerShape(Rounded.control))
                            .padding(12.dp),
                        style = Type.control,
                        color = look.text
                    )
                }
            }
        }
    }
}

@Composable
private fun RunsRow(runs: String) {
    val look = LocalLook.current
    Panel {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
            Icon("terminal", 16.dp, look.quiet)
            Text(runs, Modifier.weight(1f), style = Type.mono(Size.label), color = look.text)
        }
    }
}

@Composable
private fun PermissionLineRow(line: JSONObject) {
    val look = LocalLook.current
    val isMono = line.bool("is_mono")
    val isNew = line.bool("is_new")
    val more = line.str("more")
    Panel {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
            Icon(line.str("icon"), 16.dp, look.quiet)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        line.str("words"),
                        style = if (isMono) Type.mono(Size.label) else Type.control,
                        color = look.text
                    )
                    if (isNew) {
                        Text(
                            "New",
                            Modifier
                                .background(look.raise2, CircleShape)
                                .padding(horizontal = 6.dp, vertical = 1.dp),
                            style = Type.note,
                            color = look.quiet
                        )
                    }
                }
                if (more.isNotEmpty()) {
                    Text(more, style = Type.note, color = look.quiet)
                }
            }
        }
    }
}

@Composable
private fun RequestedSkillReader(gateway: Gateway, skill: JSONObject, modifier: Modifier) {
    val look = LocalLook.current
    var read by remember(skill) { mutableStateOf<JSONObject?>(null) }
    var trouble by remember(skill) { mutableStateOf<String?>(null) }

    LaunchedEffect(skill) {
        try {
            trouble = null
            val response = gateway.request(
                json(
                    "ask" to "read_requested_skill",
                    "permission" to skill.str("permission"),
                    "id" to skill.str("id"),
                    "name" to skill.str("name"),
                    "sum" to skill.str("sum")
                )
            ) as? JSONObject
            if (response != null) {
                read = response
            } else {
                trouble = "Couldn't read that skill."
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            trouble = error.message
        }
    }

    Column(
        modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        val shown = read
        if (shown != null) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(shown.str("title"), Modifier.semantics { heading() }, style = Type.heading, color = look.text)
                Text(shown.str("about"), style = Type.control, color = look.quiet)
            }
            shown.strings("notices").forEach { WarningLine(it) }
            SelectionContainer {
                Text(
                    shown.str("sheet"),
                    Modifier.fillMaxWidth().background(look.deep, RoundedCornerShape(Rounded.control)).padding(12.dp),
                    style = Type.mono(Size.label),
                    color = look.text
                )
            }
            val files = shown.rows("files")
            if (files.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (file in files) {
                        Row(
                            Modifier.semantics(mergeDescendants = true) {},
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(file.str("path"), Modifier.weight(1f), style = Type.mono(Size.label), color = look.text)
                            for (note in listOf(file.str("since")).filter { it.isNotEmpty() } + file.strings("notes")) {
                                Text(note, style = Type.note, color = look.quiet)
                            }
                        }
                    }
                }
            }
        } else if (trouble == null) {
            Waiting("Loading skill")
        }
        trouble?.let { FailedLine(it) }
    }
}
