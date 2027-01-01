package tools.meh.phone

import androidx.compose.foundation.layout.*
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
internal fun ConnectorsScreen(
    gateway: Gateway,
    back: () -> Unit,
    openConnector: (String) -> Unit
) {
    val look = LocalLook.current
    val connectors = gateway.state.rows("connectors")
    val summary = gateway.state.obj("settings")
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(connectors, query) {
        if (query.isEmpty()) connectors
        else connectors.filter { item ->
            item.str("name").contains(query, ignoreCase = true) ||
                item.str("subtitle").contains(query, ignoreCase = true) ||
                item.str("host").contains(query, ignoreCase = true) ||
                item.str("only_for").contains(query, ignoreCase = true)
        }
    }
    val note = if (gateway.state.bool("devices_are_old")) gateway.state.str("devices_say") else ""
    SettingsPage("Connectors", back, note, spacing = 20.dp) {
        if (summary?.bool("search_connectors") == true || typed.isNotEmpty()) {
            FilterField("Search connectors", typed, hasIcon = true) { typed = it }
        }
        when {
            connectors.isEmpty() -> Text(
                "No connectors yet. Add one in the desktop app.",
                style = Type.reading, color = look.quiet
            )
            shown.isEmpty() -> Text("No matches.", style = Type.control, color = look.quiet)
            else -> SettingsGroup {
                for (connector in shown) {
                    val mark = connector.str("mark")
                    Setting(
                        title = connector.str("name"),
                        detail = connector.str("subtitle"),
                        isEmphasized = mark == "needs_you",
                        tag = connector.str("only_for"),
                        aloud = connector.str("aloud"),
                        leading = { Icon(connector.str("icon")) },
                        trailing = { if (mark.isNotEmpty()) StateMark(mark) }
                    ) { openConnector(connector.str("id")) }
                }
            }
        }
    }
}

@Composable
internal fun ConnectorScreen(
    gateway: Gateway,
    connector: JSONObject?,
    back: () -> Unit,
    openSkills: (String) -> Unit
) {
    val look = LocalLook.current
    if (connector == null) {
        SettingsPage("Connector", back) {
            Text("This connector is no longer here.", style = Type.reading, color = look.quiet)
        }
        return
    }
    val host = connector.str("host")
    val account = connector.obj("account")
    LooksAtService(gateway, account)
    SettingsPage(connector.str("name"), back, host, trailing = { ServiceMenu(gateway, account) }) {
        account?.let { ServiceAccountCard(gateway, it) }
        val problems = connector.strings("problems")
        if (problems.isNotEmpty()) {
            SettingsGroup {
                for (problem in problems) ProblemRow(problem)
            }
        }
        ServiceToolsGroup(gateway, account)
        connector.obj("skills")?.let { skills ->
            SettingsGroup {
                HubRow(
                    icon = Icons.skill,
                    title = "Skills",
                    value = skills.str("how_many"),
                    needsYou = skills.bool("needs_you")
                ) { openSkills(skills.str("id")) }
            }
        }
        val facts = buildList {
            val usedIn = connector.str("used_in")
            if (usedIn.isNotEmpty()) add("Used in" to usedIn)
            val address = connector.str("address")
            if (address.isNotEmpty() && address != host) {
                add((if (connector.bool("is_on_the_device")) "Command" else "Address") to address)
            }
        }
        if (facts.isNotEmpty()) {
            RowGroup("Details") {
                for ((label, value) in facts) Fact(label, value)
            }
        }
    }
}

@Composable
internal fun SkillsScreen(
    gateway: Gateway,
    back: () -> Unit,
    openSource: (String) -> Unit
) {
    val look = LocalLook.current
    val sources = gateway.state.rows("skill_sources")
    val summary = gateway.state.obj("settings")
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(sources, query) {
        if (query.isEmpty()) sources
        else sources.filter { source ->
            source.str("name").contains(query, ignoreCase = true) ||
                source.str("detail").contains(query, ignoreCase = true) ||
                source.str("only_for").contains(query, ignoreCase = true) ||
                source.rows("skills").any {
                    it.str("name").contains(query, ignoreCase = true) ||
                        it.str("about").contains(query, ignoreCase = true)
                }
        }
    }
    val note = if (gateway.state.bool("devices_are_old")) gateway.state.str("devices_say") else ""
    SettingsPage("Skills", back, note, spacing = 20.dp) {
        if (summary?.bool("search_skills") == true || typed.isNotEmpty()) {
            FilterField("Search skills", typed, hasIcon = true) { typed = it }
        }
        when {
            sources.isEmpty() -> Text(
                "No skills yet. Add a repository in the desktop app.",
                style = Type.reading, color = look.quiet
            )
            shown.isEmpty() -> Text("No matches.", style = Type.control, color = look.quiet)
            else -> SettingsGroup {
                for (source in shown) {
                    val howMany = source.str("how_many")
                    val onCount = source.optInt("on_count", 0)
                    val isReading = source.bool("is_reading")
                    val needsYou = source.bool("needs_you")
                    val hasTrouble = source.str("trouble").isNotEmpty()
                    Setting(
                        title = source.str("name"),
                        detail = source.str("detail"),
                        isEmphasized = source.bool("is_loud"),
                        tag = source.str("only_for"),
                        aloud = source.str("aloud"),
                        leading = { Icon(source.str("icon")) },
                        trailing = {
                            if (isReading) {
                                CircularProgressIndicator(Modifier.size(16.dp), color = look.quiet, strokeWidth = 2.dp)
                            } else if (howMany.isNotEmpty()) {
                                Text(
                                    howMany,
                                    style = Type.control,
                                    color = if (onCount > 0) look.text else look.quiet
                                )
                            }
                            if (needsYou) StateMark("needs_you")
                            else if (hasTrouble) StateMark("failed")
                        }
                    ) { openSource(source.str("id")) }
                }
            }
        }
    }
}

@Composable
internal fun SkillSourceScreen(
    gateway: Gateway,
    source: JSONObject?,
    back: () -> Unit,
    openConnector: (String) -> Unit,
    openExtension: (String) -> Unit
) {
    val look = LocalLook.current
    if (source == null) {
        SettingsPage("Skills", back) {
            Text("This skill source is no longer here.", style = Type.reading, color = look.quiet)
        }
        return
    }
    val sourceId = source.str("id")
    val sourceName = source.str("name")
    val takesAll = source.bool("takes_all")
    val skills = source.rows("skills")
    var typed by rememberSaveable(sourceId) { mutableStateOf("") }
    var reviewing by remember { mutableStateOf<JSONObject?>(null) }
    var confirmingOff by remember { mutableStateOf<JSONObject?>(null) }
    var busyIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var trouble by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    fun toggle(skill: JSONObject, nextOn: Boolean) {
        val skillId = skill.str("id")
        if (skillId in busyIds) return
        busyIds = busyIds + skillId
        trouble = null
        scope.launch {
            try {
                gateway.setSkill(sourceId, skillId, nextOn, skill.str("sum").ifEmpty { null })
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                trouble = error.message ?: "Couldn't change that skill."
            } finally {
                busyIds = busyIds - skillId
            }
        }
    }

    val query = typed.trim()
    val shownSkills = remember(skills, query) {
        if (query.isEmpty()) skills
        else skills.filter {
            it.str("name").contains(query, ignoreCase = true) ||
                it.str("about").contains(query, ignoreCase = true)
        }
    }

    SettingsPage(sourceName, back, source.str("checked")) {
        val sourceTrouble = source.str("trouble")
        if (sourceTrouble.isNotEmpty()) {
            SettingsGroup { ProblemRow(sourceTrouble) }
        }
        if (source.bool("is_reading")) {
            SettingsGroup {
                Panel {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        CircularProgressIndicator(Modifier.size(16.dp), color = look.quiet, strokeWidth = 2.dp)
                        Text("Reading skills", style = Type.control, color = look.quiet)
                    }
                }
            }
        }
        if (skills.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("Skills", Modifier.semantics { heading() }, style = Type.heading, color = look.text)
                    val howMany = source.str("how_many")
                    if (howMany.isNotEmpty()) {
                        Text(howMany, style = Type.control, color = look.quiet)
                    }
                }
                if (source.bool("search") || typed.isNotEmpty()) {
                    FilterField("Search skills", typed, hasIcon = true) { typed = it }
                }
                if (shownSkills.isEmpty()) {
                    Text("No matches.", style = Type.control, color = look.quiet)
                } else {
                    SettingsGroup {
                        for (skill in shownSkills) {
                            val skillId = skill.str("id")
                            SkillItemRow(
                                skill = skill,
                                isBusy = skillId in busyIds,
                                onReview = { skill.obj("review")?.let { reviewing = it } },
                                onToggle = { nextOn ->
                                    if (!nextOn && takesAll) confirmingOff = skill
                                    else toggle(skill, nextOn)
                                }
                            )
                        }
                    }
                }
                if (source.bool("has_more")) {
                    Text(
                        "And more, which meh left out",
                        Modifier.padding(horizontal = 16.dp),
                        style = Type.label, color = look.quiet
                    )
                }
            }
        } else if (!source.bool("is_reading")) {
            Text("None that agents could use.", style = Type.reading, color = look.quiet)
        }
        trouble?.let { FailedLine(it) }
        source.obj("owner")?.let { owner ->
            val kind = owner.str("kind")
            SettingsGroup {
                HubRow(
                    icon = if (kind == "connector") Icons.connector else Icons.extensions,
                    title = owner.str("label")
                ) {
                    if (kind == "connector") openConnector(owner.str("id"))
                    else openExtension(owner.str("id"))
                }
            }
        }
        val group = source.str("only_for")
        if (group.isNotEmpty()) {
            RowGroup("Details") { Fact("Group", group) }
        }
        if (!gateway.manages) {
            Text(
                "Review and change skills in the desktop app.",
                Modifier.padding(horizontal = 16.dp),
                style = Type.label, color = look.quiet
            )
        }
    }

    confirmingOff?.let { skill ->
        ConfirmAction(
            title = "Turn off ${skill.str("name")}?",
            button = "Turn off",
            dismiss = { confirmingOff = null },
            confirm = {
                confirmingOff = null
                toggle(skill, false)
            }
        ) {
            Text(
                "New skills from $sourceName won't turn on automatically either.",
                style = Type.reading, color = look.quiet
            )
        }
    }

    reviewing?.let { skill ->
        SkillReview(gateway, skill, dismiss = { reviewing = null }) {
            reviewing = null
        }
    }
}

@Composable
private fun SkillItemRow(
    skill: JSONObject,
    isBusy: Boolean,
    onReview: () -> Unit,
    onToggle: (Boolean) -> Unit
) {
    val look = LocalLook.current
    val name = skill.str("name")
    val detail = skill.str("says").ifEmpty { skill.str("about") }
    val isOn = skill.bool("is_on")
    val needsReview = skill.bool("needs_review")
    val canToggle = skill.bool("can_toggle")
    val hasReview = skill.obj("review") != null
    val cantUse = skill.bool("cant_use")

    val rowBody: @Composable (@Composable () -> Unit) -> Unit = { trailing ->
        Panel {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(name, style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
                    if (detail.isNotEmpty()) {
                        Text(
                            detail,
                            style = Type.control,
                            color = if (needsReview) look.text else look.quiet
                        )
                    }
                }
                trailing()
            }
        }
    }

    when {
        canToggle -> Box(
            Modifier.press(!isBusy) { onToggle(!isOn) }.semantics(mergeDescendants = true) {
                role = Role.Switch
                toggleableState = ToggleableState(isOn)
            }
        ) {
            rowBody {
                if (isBusy) {
                    CircularProgressIndicator(Modifier.size(16.dp), color = look.quiet, strokeWidth = 2.dp)
                } else {
                    Switch(isOn)
                }
            }
        }
        hasReview -> rowBody {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                StateMark("needs_you")
                PlainButton("Review", "Review $name", action = onReview)
            }
        }
        else -> Box(Modifier.semantics(mergeDescendants = true) {}) {
            rowBody {
                if (!cantUse) {
                    Text(if (isOn) "On" else "Off", style = Type.control, color = look.quiet)
                }
            }
        }
    }
}

@Composable
internal fun ExtensionsScreen(
    gateway: Gateway,
    back: () -> Unit,
    openExtension: (String) -> Unit
) {
    val look = LocalLook.current
    val extensions = gateway.state.rows("extensions")
    val summary = gateway.state.obj("settings")
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(extensions, query) {
        if (query.isEmpty()) extensions
        else extensions.filter { item ->
            item.str("name").contains(query, ignoreCase = true) ||
                item.str("kind").contains(query, ignoreCase = true) ||
                item.str("subtitle").contains(query, ignoreCase = true)
        }
    }
    val note = if (gateway.state.bool("devices_are_old")) gateway.state.str("devices_say") else ""
    SettingsPage("Extensions", back, note, spacing = 20.dp) {
        if (summary?.bool("search_extensions") == true || typed.isNotEmpty()) {
            FilterField("Search extensions", typed, hasIcon = true) { typed = it }
        }
        when {
            extensions.isEmpty() -> Text(
                "No extensions yet. Add one in the desktop app.",
                style = Type.reading, color = look.quiet
            )
            shown.isEmpty() -> Text("No matches.", style = Type.control, color = look.quiet)
            else -> SettingsGroup {
                for (item in shown) {
                    val mark = item.str("mark")
                    Setting(
                        title = item.str("name"),
                        detail = item.str("subtitle"),
                        isEmphasized = mark == "needs_you",
                        tag = if (item.bool("is_experimental")) "Experimental" else "",
                        aloud = item.str("aloud"),
                        leading = { Icon(item.str("icon")) },
                        trailing = { if (mark.isNotEmpty()) StateMark(mark) }
                    ) { openExtension(item.str("id")) }
                }
            }
        }
    }
}

@Composable
internal fun ExtensionScreen(
    gateway: Gateway,
    item: JSONObject?,
    back: () -> Unit,
    openProfile: (String) -> Unit,
    openSkills: (String) -> Unit,
    openPage: (Where) -> Unit
) {
    val look = LocalLook.current
    if (item == null) {
        SettingsPage("Extension", back) {
            Text("This extension is no longer here.", style = Type.reading, color = look.quiet)
        }
        return
    }
    val setupNote = item.str("setup_note")
    val account = item.obj("account")
    LooksAtService(gateway, account)
    SettingsPage(item.str("name"), back, item.str("host"), trailing = { ServiceMenu(gateway, account) }) {
        account?.let { ServiceAccountCard(gateway, it) }
        if (setupNote.isNotEmpty()) {
            SettingsGroup {
                Panel {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        StateMark("needs_you")
                        Text(setupNote, Modifier.weight(1f), style = Type.control, color = look.text)
                    }
                }
            }
        }
        val problems = item.strings("problems")
        if (problems.isNotEmpty()) {
            SettingsGroup {
                for (problem in problems) ProblemRow(problem)
            }
        }
        val profiles = item.rows("profiles")
        if (profiles.isNotEmpty()) {
            RowGroup("Profiles") {
                for (profile in profiles) {
                    HubRow(Icons.profile, profile.str("name")) { openProfile(profile.str("id")) }
                }
            }
        }
        val pages = item.rows("pages")
        if (pages.isNotEmpty()) {
            RowGroup("Pages") {
                for (page in pages) {
                    HubRow(page.str("icon"), page.str("name")) {
                        openPage(Where(page = page.str("extension"), named = page.str("page")))
                    }
                }
            }
        }
        ServiceToolsGroup(gateway, account)
        item.obj("skills")?.let { skills ->
            SettingsGroup {
                HubRow(
                    icon = Icons.skill,
                    title = "Skills",
                    value = skills.str("how_many"),
                    needsYou = skills.bool("needs_you")
                ) { openSkills(skills.str("id")) }
            }
        }
        val usedIn = item.str("used_in")
        RowGroup("Details") {
            Fact("Type", item.str("kind"))
            if (usedIn.isNotEmpty()) Fact("Used in", usedIn)
        }
        if (account == null && setupNote.isEmpty() && profiles.isEmpty() && pages.isEmpty() && item.obj("skills") == null) {
            Text(
                "Manage this extension in the desktop app.",
                Modifier.padding(horizontal = 16.dp),
                style = Type.label, color = look.quiet
            )
        }
    }
}

@Composable
private fun ServiceAccountCard(gateway: Gateway, account: JSONObject) {
    val look = LocalLook.current
    val about = account.str("about")
    val owner = account.str("owner")
    val main = account.obj("main")
    val doing = account.str("doing")
    val desktopNote = account.str("desktop_note")
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SettingsGroup {
            Panel {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    if (account.bool("needs_you")) StateMark("needs_you")
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(account.str("words"), style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                        if (about.isNotEmpty()) {
                            Text(about, style = Type.control, color = look.quiet)
                        }
                    }
                    when {
                        account.bool("in_browser") -> PlainButton("Cancel") { gateway.ask("stop_sign_in") }
                        doing.isNotEmpty() -> Waiting(doing)
                        main != null -> PlainButton(main.str("words")) { gateway.act(main, owner) }
                    }
                }
            }
            if (account.bool("is_checking")) Panel(isSlim = true) { Waiting("Checking") }
            gateway.servicePage(owner)?.obj("access")?.let { ServiceAccessRow(it) }
        }
        if (desktopNote.isNotEmpty()) {
            Text(
                desktopNote,
                Modifier.padding(horizontal = 16.dp),
                style = Type.label, color = look.quiet
            )
        }
    }
}

@Composable
private fun ProblemRow(words: String) {
    Panel {
        Row(
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            StateMark("failed")
            Text(words, Modifier.weight(1f), style = Type.control, color = LocalLook.current.text)
        }
    }
}
