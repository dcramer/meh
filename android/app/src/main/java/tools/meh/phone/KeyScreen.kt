package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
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
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

private fun Gateway.pageOf(key: String) = keyPage?.takeIf { it.str("key") == key }

private class TurningOff(val agent: String, val asks: String, val says: String)

@Composable
internal fun ColumnScope.KeyLimits(gateway: Gateway, key: String, pace: String) {
    val look = LocalLook.current
    LaunchedEffect(key) { gateway.ask("look_at_key", "key" to key) }
    DisposableEffect(key) { onDispose { gateway.ask("look_at_key", "key" to JSONObject.NULL) } }
    val page = gateway.pageOf(key) ?: return
    if (!page.isNull("credit")) {
        RowGroup("Credit") {
            Panel {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(page.str("credit"), Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                    if (!page.isNull("add_credit")) PlainButton("Add credit") {
                        gateway.ask("open_link", "url" to page.str("add_credit"))
                    }
                }
            }
        }
    }
    page.obj("limits")?.let { LimitsGroup(it, pace) }
}

@Composable
internal fun ColumnScope.KeySections(gateway: Gateway, key: String, name: String) {
    val look = LocalLook.current
    var picking by rememberSaveable(key) { mutableStateOf(false) }
    val page = gateway.pageOf(key)?.takeIf { gateway.manages } ?: return
    val scope = rememberCoroutineScope()
    var turningOff by remember(key) { mutableStateOf<TurningOff?>(null) }
    suspend fun turn(agent: String, on: Boolean, sure: Boolean) {
        val asked = json("ask" to "turn_key_agent", "key" to key, "harness" to agent, "on" to on, "sure" to sure)
        val stops = gateway.request(asked) as? JSONObject
        turningOff = stops?.let { TurningOff(agent, it.str("asks"), it.str("says")) }
    }
    turningOff?.let { its ->
        ConfirmAction(its.asks, "Turn off", { turningOff = null }, {
            turningOff = null
            scope.launch { turn(its.agent, on = false, sure = true) }
        }) { Text(its.says, style = Type.reading, color = look.quiet) }
    }
    RowGroup("Agents that may use it") {
        for (agent in page.rows("agents")) {
            val on = agent.bool("is_on")
            AgentRow(agent, on) { scope.launch { turn(agent.str("harness"), !on, sure = false) } }
        }
    }
    SettingsGroup {
        Setting("Models", trailing = {
            Text(page.str("on"), style = Type.control, color = look.quiet)
            if (page.bool("needs_a_model")) StateMark("needs_you")
        }) { picking = true }
    }
    if (picking) Sheet({ picking = false }, large = true) {
        ModelsPage(gateway, key, name) { picking = false }
    }
}

@Composable
internal fun LimitsGroup(limits: JSONObject, pace: String) {
    val windows = limits.rows("windows")
    val note = limits.str("note").ifEmpty { pace }
    RowGroup("Limits") {
        Panel {
            Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                for (window in windows) Meter(window, Modifier.fillMaxWidth())
                if (note.isNotEmpty()) Text(note, style = Type.control, color = LocalLook.current.quiet)
            }
        }
    }
}

@Composable
internal fun AgentRow(agent: JSONObject, on: Boolean, turn: () -> Unit) {
    val look = LocalLook.current
    val canTurn = !agent.bool("is_turned_off")
    Box(Modifier.press(canTurn, turn).semantics(mergeDescendants = true) {
        role = Role.Switch
        toggleableState = ToggleableState(on)
    }) {
        Panel {
            Row(
                Modifier.alpha(if (canTurn) 1f else 0.5f),
                horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.width(24.dp), Alignment.Center) { Icon(agent.str("icon"), color = look.code) }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(agent.str("name"), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                    val detail = agent.str("detail")
                    if (detail.isNotEmpty()) Text(detail, style = Type.control, color = look.quiet)
                }
                Switch(on)
            }
        }
    }
}

@Composable
internal fun ColumnScope.ModelsPage(gateway: Gateway, key: String, name: String, done: () -> Unit) {
    val look = LocalLook.current
    LaunchedEffect(key) { gateway.ask("look_at_key", "key" to key) }
    val page = gateway.pageOf(key)
    val models = page?.obj("models")
    var typed by rememberSaveable(key) { mutableStateOf("") }
    var unfolded by rememberSaveable(key) { mutableStateOf(emptyList<String>()) }

    fun turn(ids: JSONArray, on: Boolean) {
        gateway.ask("turn_key_models", "key" to key, "models" to ids, "on" to on)
    }

    fun fold(what: String) {
        unfolded = if (what in unfolded) unfolded - what else unfolded + what
    }

    Row(Modifier.fillMaxWidth().height(Size.bar.grown), verticalAlignment = Alignment.CenterVertically) {
        Spacer(Modifier.width(80.dp))
        Text(
            "Models in $name", Modifier.weight(1f).semantics { heading() }, style = Type.barTitle, color = look.text,
            textAlign = TextAlign.Center, maxLines = 1, overflow = TextOverflow.Ellipsis
        )
        Box(Modifier.width(80.dp).height(Size.row).press(action = done), Alignment.Center) {
            Text("Done", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
        }
    }
    Column(
        Modifier.align(Alignment.CenterHorizontally).widthIn(max = 640.dp).fillMaxWidth().fillMaxHeight(0.92f)
            .padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        if (page != null) Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            Text(page.str("models_are_for"), Modifier.weight(1f), style = Type.note, color = look.quiet)
            Text(page.str("on"), style = Type.note, color = look.quiet)
        }
        if (models == null) {
            val waits = page?.str("waits").orEmpty()
            if (page == null || page.bool("is_coming")) Waiting(waits.ifEmpty { "Getting its models" })
            else Text(waits, style = Type.control, color = look.quiet)
            return@Column
        }
        if (!models.isNull("search")) SearchField(typed, models.str("search")) { typed = it }
        val families = models.rows("families")
        val words = typed.lowercase().split(' ').filter { it.isNotEmpty() }
        val found = families.flatMap { it.rows("front") + it.rows("older") }.filter { its ->
            val said = "${its.str("name")} ${its.str("id")}".lowercase()
            words.all { it in said }
        }
        if (found.isEmpty()) {
            Text("No matches.", style = Type.control, color = look.quiet)
            return@Column
        }
        LazyColumn(
            Modifier.weight(1f, fill = false).padding(bottom = 16.dp).clip(RoundedCornerShape(Rounded.popup)),
            verticalArrangement = Arrangement.spacedBy(2.dp)
        ) {
            if (words.isNotEmpty()) {
                models(found, isWithin = false, ::turn)
                return@LazyColumn
            }
            for (family in families) {
                val its = family.str("name")
                val open = (its in unfolded) != models.bool("open_at_once")
                item(key = "family $its") {
                    FamilyRow(family, open, { fold(its) }) {
                        turn(family.getJSONArray("turns"), family.bool("turns_on"))
                    }
                }
                if (!open) continue
                models(family.rows("front"), isWithin = true, ::turn)
                val older = family.rows("older")
                if (older.isEmpty()) continue
                val showsOlder = "older $its" in unfolded
                item(key = "older $its") { OlderRow(older.size, showsOlder) { fold("older $its") } }
                if (showsOlder) models(older, isWithin = true, ::turn)
            }
        }
    }
}

private fun LazyListScope.models(all: List<JSONObject>, isWithin: Boolean, turn: (JSONArray, Boolean) -> Unit) {
    items(all, key = { it.str("id") }) { model ->
        val look = LocalLook.current
        val on = model.bool("is_on")
        val canTurn = model.bool("can_turn")
        Box(Modifier.press(canTurn) { turn(JSONArray(listOf(model.str("id"))), !on) }.semantics(mergeDescendants = true) {
            role = Role.Checkbox
            toggleableState = ToggleableState(on)
        }) {
            Panel {
                Row(
                    Modifier.padding(start = if (isWithin) 32.dp else 0.dp).alpha(if (canTurn) 1f else 0.5f),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Tick(if (on) "all" else "none")
                    Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
                        Text(model.str("name"), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                        val says = model.str("says")
                        if (says.isNotEmpty()) Text(says, style = Type.control, color = look.quiet)
                    }
                }
            }
        }
    }
}

@Composable
private fun FamilyRow(family: JSONObject, open: Boolean, fold: () -> Unit, tick: () -> Unit) {
    val look = LocalLook.current
    val name = family.str("name")
    val ticked = family.str("ticked")
    val canTurn = family.bool("can_turn")
    Box(Modifier.press(action = fold).semantics { stateDescription = if (open) "Expanded" else "Collapsed" }) {
        Panel {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    Modifier.width(20.dp).requiredSize(Size.row).alpha(if (canTurn) 1f else 0.5f).press(canTurn, tick).semantics {
                        contentDescription = "All $name models"
                        role = Role.Checkbox
                        toggleableState = when (ticked) {
                            "all" -> ToggleableState.On
                            "some" -> ToggleableState.Indeterminate
                            else -> ToggleableState.Off
                        }
                    },
                    Alignment.Center
                ) { Tick(ticked) }
                Text(name, Modifier.padding(start = 12.dp).weight(1f), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                if (!family.isNull("says")) {
                    Text(family.str("says"), Modifier.padding(end = 12.dp), style = Type.control, color = look.quiet)
                }
                Fold(open)
            }
        }
    }
}

@Composable
private fun OlderRow(count: Int, open: Boolean, fold: () -> Unit) {
    val look = LocalLook.current
    Box(Modifier.press(action = fold).semantics { stateDescription = if (open) "Expanded" else "Collapsed" }) {
        Panel {
            Row(Modifier.padding(start = 32.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Older and other", Modifier.weight(1f), style = Type.control, color = look.text)
                Text("$count", Modifier.padding(end = 12.dp), style = Type.control, color = look.quiet)
                Fold(open)
            }
        }
    }
}

@Composable
private fun Fold(open: Boolean) = Icon("chevron-down", 14.dp, modifier = Modifier.rotate(if (open) 0f else -90f))

@Composable
private fun Tick(ticked: String) {
    val look = LocalLook.current
    val isOn = ticked != "none"
    Box(
        Modifier.size(20.dp).background(if (isOn) look.text else look.raise3, RoundedCornerShape(5.dp)),
        Alignment.Center
    ) {
        if (ticked == "all") Icon("check", 14.dp, look.ink)
        if (ticked == "some") Spacer(Modifier.size(10.dp, 2.dp).background(look.ink))
    }
}
