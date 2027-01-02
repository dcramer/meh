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

@Composable
internal fun ConnectorsScreen(
    gateway: Gateway,
    back: () -> Unit,
    openConnector: (String) -> Unit
) {
    val look = LocalLook.current
    val connectors = gateway.view.connectors
    val summary = gateway.view.settings
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(connectors, query) {
        if (query.isEmpty()) connectors
        else connectors.filter { item ->
            item.name.contains(query, ignoreCase = true) ||
                item.subtitle.contains(query, ignoreCase = true) ||
                item.host.orEmpty().contains(query, ignoreCase = true) ||
                item.onlyFor.orEmpty().contains(query, ignoreCase = true)
        }
    }
    val note = if (gateway.devices.isOld) gateway.devices.says else ""
    SettingsPage("Connectors", back, note, spacing = 20.dp) {
        if (summary.searchConnectors || typed.isNotEmpty()) {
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
                    val mark = connector.mark
                    Setting(
                        title = connector.name,
                        detail = connector.subtitle,
                        isEmphasized = mark == RowState.NeedsYou,
                        tag = connector.onlyFor.orEmpty(),
                        aloud = connector.aloud,
                        leading = { Icon(connector.icon) },
                        trailing = { if (mark != null) StateMark(mark) }
                    ) { openConnector(connector.id) }
                }
            }
        }
    }
}

@Composable
internal fun ConnectorScreen(
    gateway: Gateway,
    connector: ConnectorInfo?,
    back: () -> Unit,
    openSkills: (String) -> Unit
) {
    val look = LocalLook.current
    if (connector == null) {
        SettingsPage("Connector", back) {
            Text("This connector is no longer available.", style = Type.reading, color = look.quiet)
        }
        return
    }
    val host = connector.host.orEmpty()
    val account = connector.account
    LooksAtService(gateway, account)
    SettingsPage(connector.name, back, host, trailing = { ServiceMenu(gateway, account) }) {
        ServiceAccountCard(gateway, account)
        val problems = connector.problems
        if (problems.isNotEmpty()) {
            SettingsGroup {
                for (problem in problems) ProblemRow(problem)
            }
        }
        ServiceToolsGroup(gateway, account)
        connector.skills?.let { skills ->
            SettingsGroup {
                HubRow(
                    icon = Icons.skill,
                    title = "Skills",
                    value = skills.howMany,
                    needsYou = skills.needsYou
                ) { openSkills(skills.id) }
            }
        }
        val facts = buildList {
            val usedIn = connector.usedIn.orEmpty()
            if (usedIn.isNotEmpty()) add("Used in" to usedIn)
            val address = connector.address
            if (address.isNotEmpty() && address != host) {
                add((if (connector.isOnTheDevice) "Command" else "Address") to address)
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
    val sources = gateway.view.skillSources
    val summary = gateway.view.settings
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(sources, query) {
        if (query.isEmpty()) sources
        else sources.filter { source ->
            source.name.contains(query, ignoreCase = true) ||
                source.detail.contains(query, ignoreCase = true) ||
                source.onlyFor.orEmpty().contains(query, ignoreCase = true) ||
                source.skills.any {
                    it.name.contains(query, ignoreCase = true) ||
                        it.about.contains(query, ignoreCase = true)
                }
        }
    }
    val note = if (gateway.devices.isOld) gateway.devices.says else ""
    SettingsPage("Skills", back, note, spacing = 20.dp) {
        if (summary.searchSkills || typed.isNotEmpty()) {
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
                    val howMany = source.howMany
                    val onCount = source.onCount
                    val isReading = source.isReading
                    val needsYou = source.needsYou
                    val hasTrouble = source.trouble.orEmpty().isNotEmpty()
                    Setting(
                        title = source.name,
                        detail = source.detail,
                        isEmphasized = source.isLoud,
                        tag = source.onlyFor.orEmpty(),
                        aloud = source.aloud,
                        leading = { Icon(source.icon) },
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
                            if (needsYou) StateMark(RowState.NeedsYou)
                            else if (hasTrouble) StateMark(RowState.Failed)
                        }
                    ) { openSource(source.id) }
                }
            }
        }
    }
}

@Composable
internal fun SkillSourceScreen(
    gateway: Gateway,
    source: SkillSourceInfo?,
    back: () -> Unit,
    openConnector: (String) -> Unit,
    openExtension: (String) -> Unit
) {
    val look = LocalLook.current
    if (source == null) {
        SettingsPage("Skills", back) {
            Text("This skill source is no longer available.", style = Type.reading, color = look.quiet)
        }
        return
    }
    val sourceId = source.id
    val sourceName = source.name
    val takesAll = source.takesAll
    val skills = source.skills
    var typed by rememberSaveable(sourceId) { mutableStateOf("") }
    var reviewing by remember { mutableStateOf<ReviewableSkill?>(null) }
    var confirmingOff by remember { mutableStateOf<SkillSourceSkill?>(null) }
    var busyIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var trouble by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    fun toggle(skill: SkillSourceSkill, nextOn: Boolean) {
        val skillId = skill.id
        if (skillId in busyIds) return
        busyIds = busyIds + skillId
        trouble = null
        scope.launch {
            try {
                gateway.setSkill(sourceId, skillId, nextOn, skill.sum)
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
            it.name.contains(query, ignoreCase = true) ||
                it.about.contains(query, ignoreCase = true)
        }
    }

    SettingsPage(sourceName, back, source.checked.orEmpty()) {
        val sourceTrouble = source.trouble.orEmpty()
        if (sourceTrouble.isNotEmpty()) {
            SettingsGroup { ProblemRow(sourceTrouble) }
        }
        if (source.isReading) {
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
                    val howMany = source.howMany
                    if (howMany.isNotEmpty()) {
                        Text(howMany, style = Type.control, color = look.quiet)
                    }
                }
                if (source.search || typed.isNotEmpty()) {
                    FilterField("Search skills", typed, hasIcon = true) { typed = it }
                }
                if (shownSkills.isEmpty()) {
                    Text("No matches.", style = Type.control, color = look.quiet)
                } else {
                    SettingsGroup {
                        for (skill in shownSkills) {
                            val skillId = skill.id
                            SkillItemRow(
                                skill = skill,
                                isBusy = skillId in busyIds,
                                onReview = { skill.review?.let { reviewing = it } },
                                onToggle = { nextOn ->
                                    if (!nextOn && takesAll) confirmingOff = skill
                                    else toggle(skill, nextOn)
                                }
                            )
                        }
                    }
                }
                if (source.hasMore) {
                    Text(
                        "Some items aren't shown",
                        Modifier.padding(horizontal = 16.dp),
                        style = Type.label, color = look.quiet
                    )
                }
            }
        } else if (!source.isReading) {
            Text("No compatible skills found.", style = Type.reading, color = look.quiet)
        }
        trouble?.let { FailedLine(it) }
        source.owner?.let { owner ->
            val kind = owner.kind
            SettingsGroup {
                HubRow(
                    icon = if (kind == SkillSourceKind.Connector) Icons.connector else Icons.extensions,
                    title = owner.label
                ) {
                    if (kind == SkillSourceKind.Connector) openConnector(owner.id)
                    else openExtension(owner.id)
                }
            }
        }
        val group = source.onlyFor.orEmpty()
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
            title = "Turn off ${skill.name}?",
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
    skill: SkillSourceSkill,
    isBusy: Boolean,
    onReview: () -> Unit,
    onToggle: (Boolean) -> Unit
) {
    val look = LocalLook.current
    val name = skill.name
    val detail = skill.says.orEmpty().ifEmpty { skill.about }
    val isOn = skill.isOn
    val needsReview = skill.needsReview
    val canToggle = skill.canToggle
    val hasReview = skill.review != null
    val cantUse = skill.cantUse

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
                StateMark(RowState.NeedsYou)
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
    val extensions = gateway.view.extensions
    val summary = gateway.view.settings
    var typed by rememberSaveable { mutableStateOf("") }
    val query = typed.trim()
    val shown = remember(extensions, query) {
        if (query.isEmpty()) extensions
        else extensions.filter { item ->
            item.name.contains(query, ignoreCase = true) ||
                item.kind.contains(query, ignoreCase = true) ||
                item.subtitle.contains(query, ignoreCase = true)
        }
    }
    val note = if (gateway.devices.isOld) gateway.devices.says else ""
    SettingsPage("Extensions", back, note, spacing = 20.dp) {
        if (summary.searchExtensions || typed.isNotEmpty()) {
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
                    val mark = item.mark
                    Setting(
                        title = item.name,
                        detail = item.subtitle,
                        isEmphasized = mark == RowState.NeedsYou,
                        tag = if (item.isExperimental) "Experimental" else "",
                        aloud = item.aloud,
                        leading = { Icon(item.icon) },
                        trailing = { if (mark != null) StateMark(mark) }
                    ) { openExtension(item.id) }
                }
            }
        }
    }
}

@Composable
internal fun ExtensionScreen(
    gateway: Gateway,
    item: ExtensionInfo?,
    back: () -> Unit,
    openProfile: (String) -> Unit,
    openSkills: (String) -> Unit,
    openPage: (Where) -> Unit
) {
    val look = LocalLook.current
    if (item == null) {
        SettingsPage("Extension", back) {
            Text("This extension is no longer available.", style = Type.reading, color = look.quiet)
        }
        return
    }
    val setupNote = item.setupNote.orEmpty()
    val account = item.account
    LooksAtService(gateway, account)
    SettingsPage(item.name, back, item.host.orEmpty(), trailing = { ServiceMenu(gateway, account) }) {
        account?.let { ServiceAccountCard(gateway, it) }
        if (setupNote.isNotEmpty()) {
            SettingsGroup {
                Panel {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        StateMark(RowState.NeedsYou)
                        Text(setupNote, Modifier.weight(1f), style = Type.control, color = look.text)
                    }
                }
            }
        }
        val problems = item.problems
        if (problems.isNotEmpty()) {
            SettingsGroup {
                for (problem in problems) ProblemRow(problem)
            }
        }
        val profiles = item.profiles
        if (profiles.isNotEmpty()) {
            RowGroup("Profiles") {
                for (profile in profiles) {
                    HubRow(Icons.profile, profile.name) { openProfile(profile.id) }
                }
            }
        }
        val pages = item.pages
        if (pages.isNotEmpty()) {
            RowGroup("Pages") {
                for (page in pages) {
                    HubRow(page.icon, page.name) {
                        openPage(Where(page = page.extensionId, named = page.page.orEmpty()))
                    }
                }
            }
        }
        ServiceToolsGroup(gateway, account)
        item.skills?.let { skills ->
            SettingsGroup {
                HubRow(
                    icon = Icons.skill,
                    title = "Skills",
                    value = skills.howMany,
                    needsYou = skills.needsYou
                ) { openSkills(skills.id) }
            }
        }
        val usedIn = item.usedIn.orEmpty()
        RowGroup("Details") {
            Fact("Type", item.kind)
            if (usedIn.isNotEmpty()) Fact("Used in", usedIn)
        }
        if (account == null && setupNote.isEmpty() && profiles.isEmpty() && pages.isEmpty() && item.skills == null) {
            Text(
                "Manage this extension in the desktop app.",
                Modifier.padding(horizontal = 16.dp),
                style = Type.label, color = look.quiet
            )
        }
    }
}

@Composable
private fun ServiceAccountCard(gateway: Gateway, account: ServiceAccount) {
    val look = LocalLook.current
    val about = account.about
    val owner = account.owner
    val main = account.main
    val doing = account.doing.orEmpty()
    val desktopNote = account.desktopNote.orEmpty()
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SettingsGroup {
            Panel {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    if (account.needsYou) StateMark(RowState.NeedsYou)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(account.words, style = Type.sans(Size.control, FontWeight.Medium), color = look.text)
                        if (about.isNotEmpty()) {
                            Text(about, style = Type.control, color = look.quiet)
                        }
                    }
                    when {
                        account.inBrowser -> PlainButton("Cancel") { gateway.ask("stop_sign_in") }
                        doing.isNotEmpty() -> Waiting(doing)
                        main != null -> PlainButton(main.label) { gateway.act(main.action, owner) }
                    }
                }
            }
            if (account.isChecking) Panel(isSlim = true) { Waiting("Checking") }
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
            StateMark(RowState.Failed)
            Text(words, Modifier.weight(1f), style = Type.control, color = LocalLook.current.text)
        }
    }
}
