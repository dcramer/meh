package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun SkillReview(gateway: Gateway, skill: ReviewableSkill, dismiss: () -> Unit, isOn: () -> Unit) {
    val sent = remember(skill) { JSONObject(phoneJson.encodeToString(skill)) }
    var read by remember { mutableStateOf<JSONObject?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    var isTurning by remember { mutableStateOf(false) }
    var confirmingLeave by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    suspend fun trying(does: suspend () -> Unit) = try {
        trouble = null
        does()
    } catch (error: CancellationException) {
        throw error
    } catch (error: Exception) {
        trouble = error.message
    }

    LaunchedEffect(skill) {
        trying { read = gateway.request(json("ask" to "review_skill", "skill" to sent)) as? JSONObject }
    }

    Sheet(dismiss, large = true) {
        Column(Modifier.fillMaxHeight(0.9f)) {
            Column(
                Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp)
            ) {
                val shown = read
                if (shown != null) Shown(shown) else if (trouble == null) Waiting("Loading skill")
                trouble?.let { FailedLine(it) }
            }
            Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val approves = skill.hasChanged
                if (approves && !skill.isOn) {
                    PlainButton("Leave it off") {
                        if (skill.takesAll) {
                            confirmingLeave = true
                        } else {
                            gateway.ask("leave_skill_off", "skill" to sent)
                            dismiss()
                        }
                    }
                } else {
                    PlainButton("Cancel", action = dismiss)
                }
                SubmitButton(
                    if (approves) "Approve" else if (isTurning) "Turning on" else "Turn on", read != null && !isTurning, Modifier.weight(1f)
                ) {
                    val sum = read?.str("sum") ?: return@SubmitButton
                    isTurning = true
                    scope.launch {
                        trying {
                            gateway.request(json("ask" to "turn_skill_on", "skill" to sent, "sum" to sum))
                            isOn()
                        }
                        isTurning = false
                    }
                }
            }
        }
    }

    if (confirmingLeave) {
        ConfirmAction(
            title = "Leave ${skill.name} off?",
            button = "Leave it off",
            dismiss = { confirmingLeave = false },
            confirm = {
                confirmingLeave = false
                gateway.ask("leave_skill_off", "skill" to sent)
                dismiss()
            }
        ) {
            Text(
                "New skills from ${skill.source} won't turn on automatically either.",
                style = Type.reading, color = LocalLook.current.quiet
            )
        }
    }
}

@Composable
private fun Shown(read: JSONObject) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(read.str("title"), Modifier.semantics { heading() }, style = Type.heading, color = look.text)
        Text(read.str("about"), style = Type.control, color = look.quiet)
    }
    read.strings("notices").forEach { WarningLine(it) }
    SelectionContainer {
        Text(
            read.str("sheet"),
            Modifier.fillMaxWidth().background(look.deep, RoundedCornerShape(Rounded.control)).padding(12.dp),
            style = Type.mono(Size.label), color = look.text
        )
    }
    val files = read.rows("files")
    if (files.isEmpty()) return
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (file in files) {
            Row(
                Modifier.semantics(mergeDescendants = true) {},
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically
            ) {
                Text(file.str("path"), Modifier.weight(1f), style = Type.mono(Size.label), color = look.text)
                for (note in listOf(file.str("since")).filter { it.isNotEmpty() } + file.strings("notes")) {
                    Text(note, style = Type.note, color = look.quiet)
                }
            }
        }
    }
}
