package tools.meh.phone

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class AccessRevoked {
    @SerialName("blocked") Blocked,
    @SerialName("removed") Removed,
}

@Serializable
data class AgentChoice(
    val harness: String,
    val icon: String,
    val name: String,
    @SerialName("site_name") val siteName: String?
)

@Serializable
enum class AgentUpdateAction {
    @SerialName("check") Check,
    @SerialName("update") Update,
}

@Serializable
data class AgentUpdateBehind(
    val device: String,
    val name: String,
    val version: String,
    @SerialName("went_wrong") val wentWrong: Boolean,
    val words: String
)

@Serializable
data class AgentUpdateInfo(
    val action: AgentUpdateAction?,
    val behind: List<AgentUpdateBehind>,
    val checked: String,
    val name: String,
    val title: String
)

@Serializable
data class ArchiveQuestion(
    val button: String,
    val text: String,
    val title: String
)

@Serializable
sealed interface ArtifactMenuAction {
    @Serializable
    @SerialName("open")
    data object Open : ArtifactMenuAction

    @Serializable
    @SerialName("ask")
    data object Ask : ArtifactMenuAction

    @Serializable
    @SerialName("pin")
    data class Pin(
        val pinned: Boolean
    ) : ArtifactMenuAction

    @Serializable
    @SerialName("move_to")
    data class MoveTo(
        val thread: String
    ) : ArtifactMenuAction

    @Serializable
    @SerialName("archive")
    data object Archive : ArtifactMenuAction

    @Serializable
    @SerialName("restore")
    data object Restore : ArtifactMenuAction

    @Serializable
    @SerialName("rename")
    data object Rename : ArtifactMenuAction

    @Serializable
    @SerialName("settings")
    data object Settings : ArtifactMenuAction

    @Serializable
    @SerialName("show_history")
    data object ShowHistory : ArtifactMenuAction

    @Serializable
    @SerialName("view_source")
    data object ViewSource : ArtifactMenuAction

    @Serializable
    @SerialName("export_html")
    data object ExportHtml : ArtifactMenuAction

    @Serializable
    @SerialName("reload")
    data object Reload : ArtifactMenuAction

    @Serializable
    @SerialName("pause_inspection")
    data object PauseInspection : ArtifactMenuAction

    @Serializable
    @SerialName("resume_inspection")
    data object ResumeInspection : ArtifactMenuAction

    @Serializable
    @SerialName("delete")
    data object Delete : ArtifactMenuAction

    @Serializable
    @SerialName("open_extension")
    data class OpenExtension(
        @SerialName("extension_id") val extensionId: String
    ) : ArtifactMenuAction

    @Serializable
    @SerialName("open_thread")
    data class OpenThread(
        val thread: String
    ) : ArtifactMenuAction

    @Serializable
    @SerialName("submenu")
    data class Submenu(
        val groups: List<List<ArtifactMenuItem>>
    ) : ArtifactMenuAction
}

@Serializable
data class ArtifactMenuItem(
    val action: ArtifactMenuAction,
    val icon: String,
    @SerialName("is_destructive") val isDestructive: Boolean,
    val name: String
)

@Serializable
sealed interface ArtifactOverflowAction {
    @Serializable
    @SerialName("show_more")
    data class ShowMore(
        val count: Long
    ) : ArtifactOverflowAction

    @Serializable
    @SerialName("show_less")
    data object ShowLess : ArtifactOverflowAction

    @Serializable
    @SerialName("show_all")
    data class ShowAll(
        val total: Long
    ) : ArtifactOverflowAction
}

@Serializable
data class AutomationFindingLine(
    val age: String,
    val aloud: String,
    @SerialName("automation_name") val automationName: String,
    @SerialName("can_dismiss") val canDismiss: Boolean,
    val id: String,
    @SerialName("is_error") val isError: Boolean,
    @SerialName("owner_name") val ownerName: String,
    val summary: String,
    val thread: String?
)

@Serializable
data class BillingOptions(
    @SerialName("key_names") val keyNames: String?,
    val keys: List<KeyChoice>,
    @SerialName("oauth_providers") val oauthProviders: List<OAuthProviderChoice>,
    val plans: List<PlanChoice>
)

@Serializable
data class CleanedUp(
    val freed: String,
    val threads: List<LoadThread>
)

@Serializable
data class ClientSwitch(
    val detail: String,
    val on: Boolean,
    val scope: String,
    val title: String
)

@Serializable
data class ConnectorInfo(
    val account: ServiceAccount,
    val address: String,
    val aloud: String,
    val host: String?,
    val icon: String,
    val id: String,
    @SerialName("is_on_the_device") val isOnTheDevice: Boolean,
    val mark: RowState?,
    val name: String,
    @SerialName("needs_you") val needsYou: Boolean,
    @SerialName("only_for") val onlyFor: String?,
    val problems: List<String>,
    val skills: LinkedSkills?,
    val subtitle: String,
    @SerialName("used_in") val usedIn: String?
)

@Serializable
enum class ConversationView {
    @SerialName("transcript") Transcript,
    @SerialName("summary") Summary,
}

@Serializable
data class DeviceAction(
    val command: DeviceCommand,
    val device: String,
    val label: String
)

@Serializable
sealed interface DeviceCommand {
    @Serializable
    @SerialName("settle")
    data class Settle(
        val question: String
    ) : DeviceCommand

    @Serializable
    @SerialName("suspend")
    data object Suspend : DeviceCommand

    @Serializable
    @SerialName("resume")
    data object Resume : DeviceCommand

    @Serializable
    @SerialName("remove")
    data object Remove : DeviceCommand
}

@Serializable
data class DeviceInfo(
    @SerialName("agent_names") val agentNames: String,
    val agents: List<String>,
    @SerialName("can_change_scopes") val canChangeScopes: Boolean,
    @SerialName("can_manage") val canManage: Boolean,
    @SerialName("can_rename") val canRename: Boolean,
    val gateway: Boolean,
    val graphics: String?,
    val icon: String,
    val id: String,
    @SerialName("installing_agents") val installingAgents: List<String>,
    @SerialName("is_online") val isOnline: Boolean,
    @SerialName("is_short") val isShort: Boolean,
    val kind: String?,
    val mark: RowState?,
    val name: String,
    val needs: List<DeviceNeed>,
    val release: String,
    val removal: DeviceRemoval,
    val says: String,
    val state: String,
    val suspended: Boolean,
    val switches: List<ClientSwitch>,
    val system: String,
    val tags: List<String>,
    val worker: Boolean,
    val you: Boolean
)

@Serializable
data class DeviceList(
    val devices: List<DeviceInfo>,
    @SerialName("is_old") val isOld: Boolean,
    val says: String
)

@Serializable
data class DeviceLoad(
    val beside: String?,
    val device: String,
    @SerialName("is_old") val isOld: Boolean,
    val meters: List<LoadMeter>,
    @SerialName("opens_on") val opensOn: LoadKind,
    val report: LoadDetails?,
    @SerialName("why_none") val whyNone: String?
)

@Serializable
data class DeviceNeed(
    val actions: List<DeviceAction>,
    @SerialName("sign_in") val signIn: SignInButton?,
    val state: RowState,
    val words: String
)

@Serializable
data class DeviceRemoval(
    val commands: List<String>,
    val says: String
)

@Serializable
data class DiskPart(
    val name: String,
    val share: Double,
    val size: String
)

@Serializable
data class ExtensionInfo(
    val account: ServiceAccount?,
    val aloud: String,
    val host: String?,
    val icon: String,
    val id: String,
    @SerialName("is_experimental") val isExperimental: Boolean,
    val kind: String,
    val mark: RowState?,
    val name: String,
    @SerialName("needs_you") val needsYou: Boolean,
    val pages: List<ExtensionPageRef>,
    val problems: List<String>,
    val profiles: List<ExtensionProfileRef>,
    @SerialName("setup_note") val setupNote: String?,
    val skills: LinkedSkills?,
    val subtitle: String,
    @SerialName("used_in") val usedIn: String?
)

@Serializable
data class ExtensionPageRef(
    @SerialName("extension_id") val extensionId: String,
    val icon: String,
    val name: String,
    val page: String?
)

@Serializable
data class ExtensionProfileRef(
    val id: String,
    val name: String
)

@Serializable
data class FoundGroup(
    val found: List<FoundItem>,
    val name: String
)

@Serializable
data class FoundItem(
    val age: String?,
    val detail: String,
    @SerialName("is_archived") val isArchived: Boolean,
    val mark: FoundMark,
    val message: FoundMessage?,
    val place: FoundPlace,
    val title: String
)

@Serializable
sealed interface FoundMark {
    @Serializable
    @SerialName("icon")
    data class Icon(
        val name: String
    ) : FoundMark

    @Serializable
    @SerialName("project")
    data class Project(
        val icon: ProjectIcon
    ) : FoundMark

    @Serializable
    @SerialName("state")
    data class State(
        @SerialName("is_working") val isWorking: Boolean,
        val state: RowState
    ) : FoundMark
}

@Serializable
data class FoundMessage(
    val icon: String?,
    val parts: List<FoundPart>,
    val seq: Long,
    val words: List<String>
)

@Serializable
data class FoundPart(
    @SerialName("is_found") val isFound: Boolean,
    val text: String
)

@Serializable
sealed interface FoundPlace {
    @Serializable
    @SerialName("thread")
    data class Thread(
        val id: String
    ) : FoundPlace

    @Serializable
    @SerialName("project")
    data class Project(
        val id: String
    ) : FoundPlace

    @Serializable
    @SerialName("artifact")
    data class Artifact(
        val id: String,
        val name: String
    ) : FoundPlace

    @Serializable
    @SerialName("new_thread")
    data object NewThread : FoundPlace

    @Serializable
    @SerialName("new_space")
    data object NewSpace : FoundPlace

    @Serializable
    @SerialName("settings")
    data class Settings(
        val page: SettingsPage
    ) : FoundPlace

    @Serializable
    @SerialName("profile")
    data class Profile(
        val id: String
    ) : FoundPlace

    @Serializable
    @SerialName("device")
    data class Device(
        val id: String
    ) : FoundPlace

    @Serializable
    @SerialName("connector")
    data class Connector(
        val id: String
    ) : FoundPlace

    @Serializable
    @SerialName("skill_source")
    data class SkillSource(
        val from: String
    ) : FoundPlace

    @Serializable
    @SerialName("notifications")
    data object Notifications : FoundPlace

    @Serializable
    @SerialName("page")
    data class Page(
        @SerialName("extension_id") val extensionId: String,
        val page: String?,
        val project: String?
    ) : FoundPlace
}

@Serializable
data class GatewayStatus(
    @SerialName("access_revoked") val accessRevoked: AccessRevoked?,
    val address: String?,
    val gateway: String?,
    @SerialName("gateway_key") val gatewayKey: String?,
    @SerialName("last_heard_ms") val lastHeardMs: Long?,
    @SerialName("outbox_waiting") val outboxWaiting: Long,
    val standing: Standing,
    val you: String?
)

@Serializable
data class HiddenRows(
    val says: String,
    val state: RowState
)

@Serializable
data class KeyChoice(
    val agents: List<ProviderAgent>,
    val harness: String?,
    val icon: String,
    val id: String,
    val name: String,
    @SerialName("needs_a_name") val needsAName: Boolean,
    val says: String,
    val starts: String,
    val title: String
)

@Serializable
data class LastOpen(
    @SerialName("is_covered") val isCovered: Boolean,
    val thread: String?
)

@Serializable
data class LimitWindow(
    val left: Double?,
    val low: Boolean,
    val name: String,
    val resets: String,
    @SerialName("says_left") val saysLeft: String?
)

@Serializable
data class LinkedSkills(
    @SerialName("how_many") val howMany: String,
    val id: String,
    @SerialName("needs_you") val needsYou: Boolean
)

@Serializable
data class LoadDay(
    @SerialName("has_data") val hasData: Boolean,
    val scale: LoadScale,
    val split: LoadSplit?,
    val steps: List<LoadStep?>,
    val threads: LoadThreads,
    val times: List<String>,
    val title: String
)

@Serializable
data class LoadDetails(
    val cleaned: CleanedUp?,
    val cpu: LoadDay,
    val disk: LoadDisk,
    @SerialName("has_threads") val hasThreads: Boolean,
    val memory: LoadDay
)

@Serializable
data class LoadDisk(
    @SerialName("of_used") val ofUsed: String,
    val parts: List<DiskPart>,
    val threads: LoadThreads,
    val title: String,
    val total: String
)

@Serializable
enum class LoadKind {
    @SerialName("cpu") Cpu,
    @SerialName("memory") Memory,
    @SerialName("disk") Disk,
}

@Serializable
data class LoadMeter(
    @SerialName("is_short") val isShort: Boolean,
    val kind: LoadKind,
    val name: String,
    @SerialName("needs_you") val needsYou: Boolean,
    val note: String,
    val percent: Long,
    val value: String
)

@Serializable
data class LoadScale(
    val bottom: String,
    val middle: String,
    val top: String
)

@Serializable
data class LoadSplit(
    val others: String?,
    val threads: String?
)

@Serializable
data class LoadStep(
    val others: Double,
    val threads: Double
)

@Serializable
data class LoadThread(
    val about: String,
    val says: String,
    val thread: String,
    val title: String
)

@Serializable
data class LoadThreads(
    val heading: String,
    val lines: List<LoadThread>,
    val none: String
)

@Serializable
enum class MoveDirection {
    @SerialName("up") Up,
    @SerialName("down") Down,
}

@Serializable
data class NotificationDay(
    val lines: List<NotificationLine>,
    val name: String
)

@Serializable
data class NotificationHistory(
    @SerialName("can_clear") val canClear: Boolean,
    val complete: Boolean,
    val days: List<NotificationDay>,
    @SerialName("ends_with") val endsWith: String?,
    @SerialName("is_security") val isSecurity: Boolean
)

@Serializable
data class NotificationLine(
    val age: String,
    val aloud: String,
    @SerialName("can_put_back") val canPutBack: Boolean,
    @SerialName("can_read") val canRead: Boolean,
    @SerialName("can_restore") val canRestore: Boolean,
    val detail: String,
    val icon: String,
    val id: String,
    @SerialName("is_unread") val isUnread: Boolean,
    val logo: String?,
    val security: SecurityEntry?,
    val state: RowState,
    @SerialName("takes_a_click") val takesAClick: Boolean,
    val thread: String?,
    val title: String,
    val tone: Tone?,
    val version: String?,
    val within: String?,
    val words: String?
)

@Serializable
data class OAuthProviderChoice(
    val agents: List<ProviderAgent>,
    @SerialName("allows_key") val allowsKey: Boolean,
    val icon: String,
    val id: String,
    val name: String,
    @SerialName("needs_a_name") val needsAName: Boolean,
    val says: String
)

@Serializable
data class PhoneView(
    @SerialName("agent_choices") val agentChoices: List<AgentChoice>,
    @SerialName("all_quiet") val allQuiet: String,
    @SerialName("artifact_glyphs") val artifactGlyphs: List<String>,
    @SerialName("automation_findings") val automationFindings: List<AutomationFindingLine>,
    @SerialName("billing_options") val billingOptions: BillingOptions,
    @SerialName("can_admin") val canAdmin: Boolean,
    @SerialName("can_create_space") val canCreateSpace: Boolean,
    @SerialName("can_operate") val canOperate: Boolean,
    val connectors: List<ConnectorInfo>,
    @SerialName("conversation_view") val conversationView: ConversationView,
    val devices: DeviceList,
    val extensions: List<ExtensionInfo>,
    val greeting: String,
    val groups: List<String>,
    val history: NotificationHistory?,
    val illustration: String,
    val last: LastOpen?,
    val manages: Boolean,
    @SerialName("new_needs_project") val newNeedsProject: Boolean,
    val news: RowState?,
    @SerialName("page_groups") val pageGroups: List<SidebarPageGroup>,
    val pages: List<SidebarPage>,
    @SerialName("pinned_artifacts") val pinnedArtifacts: List<PinnedArtifact>,
    val profiles: List<ProfileInfo>,
    val projects: List<ProjectInfo>,
    @SerialName("push_relay") val pushRelay: Boolean,
    val sections: List<SidebarSection>,
    val settings: SettingsSummary,
    @SerialName("sign_ins") val signIns: List<String>,
    @SerialName("skill_sources") val skillSources: List<SkillSourceInfo>,
    val synced: Boolean,
    val threads: Map<String, ThreadInfo>,
    val todos: List<Todo>,
    @SerialName("unpinned_pages_unread") val unpinnedPagesUnread: UnreadTone?,
    val unread: List<NotificationLine>,
    val updates: List<UpdateLine>,
    val updating: UpdateMark?,
    val waiting: List<String>,
    val words: List<SpeechWord>,
    val workers: Long
)

@Serializable
data class PinnedArtifact(
    val icon: String,
    val id: String,
    val menu: List<List<ArtifactMenuItem>>,
    val name: String
)

@Serializable
data class PlanChoice(
    val detail: String,
    val harness: String,
    val icon: String,
    val method: SignInMethod,
    val name: String
)

@Serializable
data class ProfileDevice(
    @SerialName("can_sign_in") val canSignIn: Boolean,
    val detail: String,
    val icon: String,
    val id: String,
    val name: String,
    @SerialName("signed_in") val signedIn: Boolean
)

@Serializable
data class ProfileEnvVar(
    val name: String,
    val value: String
)

@Serializable
data class ProfileInfo(
    val account: String,
    val agent: String,
    @SerialName("agent_update") val agentUpdate: AgentUpdateInfo?,
    val aloud: String,
    @SerialName("can_sign_in_again") val canSignInAgain: Boolean,
    val devices: List<ProfileDevice>,
    @SerialName("devices_say") val devicesSay: String,
    val env: List<ProfileEnvVar>,
    val group: String?,
    val harness: String,
    @SerialName("has_update") val hasUpdate: Boolean,
    val icon: String,
    val id: String,
    @SerialName("is_low") val isLow: Boolean,
    @SerialName("is_oauth_provider") val isOauthProvider: Boolean,
    val key: String?,
    @SerialName("lacks_a_model") val lacksAModel: Boolean,
    val limits: ProfileLimits?,
    val name: String,
    val needs: String?,
    @SerialName("needs_you") val needsYou: Boolean,
    val provider: String?,
    @SerialName("remove_summary") val removeSummary: String,
    val same: List<String>,
    val says: String,
    @SerialName("sign_in_button") val signInButton: String?,
    @SerialName("sign_in_method") val signInMethod: SignInMethod?,
    @SerialName("sign_in_on") val signInOn: String?
)

@Serializable
data class ProfileLimits(
    val note: String?,
    val windows: List<LimitWindow>
)

@Serializable
sealed interface ProjectIcon {
    @Serializable
    @SerialName("tile")
    data class Tile(
        val glyph: String?,
        val image: ProjectImage?,
        val label: String,
        val tint: Long
    ) : ProjectIcon

    @Serializable
    @SerialName("chat")
    data object Chat : ProjectIcon
}

@Serializable
data class ProjectImage(
    @SerialName("fades_on_dark") val fadesOnDark: Boolean,
    @SerialName("fades_on_light") val fadesOnLight: Boolean,
    val sum: String
)

@Serializable
data class ProjectInfo(
    val id: String,
    val name: String
)

@Serializable
data class Proof(
    val name: String,
    val text: List<ProofLine>,
    val word: String
)

@Serializable
data class ProofLine(
    val mark: ProofMark,
    val text: String
)

@Serializable
enum class ProofMark {
    @SerialName("added") Added,
    @SerialName("removed") Removed,
    @SerialName("same") Same,
}

@Serializable
data class ProviderAgent(
    val harness: String,
    val icon: String,
    val name: String
)

@Serializable
data class PullRequest(
    val icon: String,
    @SerialName("is_open") val isOpen: Boolean,
    val number: Long,
    val says: String,
    val status: String,
    val title: String,
    val tone: Tone,
    val url: String
)

@Serializable
data class PullRequests(
    val each: List<PullRequest>,
    val icon: String,
    val says: String,
    val tone: Tone,
    val words: String
)

@Serializable
data class ReviewableSkill(
    val from: String,
    @SerialName("has_changed") val hasChanged: Boolean,
    val id: String,
    @SerialName("is_on") val isOn: Boolean,
    val name: String,
    val source: String,
    @SerialName("takes_all") val takesAll: Boolean
)

@Serializable
data class RowMove(
    val direction: MoveDirection,
    val words: String
)

@Serializable
enum class RowState {
    @SerialName("needs_you") NeedsYou,
    @SerialName("failed") Failed,
    @SerialName("unread") Unread,
    @SerialName("working") Working,
    @SerialName("later") Later,
    @SerialName("quiet") Quiet,
}

@Serializable
data class SearchResults(
    val empty: String?,
    val groups: List<FoundGroup>,
    val note: String?,
    val typed: String
)

@Serializable
data class SecurityEntry(
    @SerialName("has_more") val hasMore: Boolean,
    val proof: List<Proof>,
    val summary: String?,
    val thread: String?
)

@Serializable
data class ServiceAccount(
    val about: String,
    @SerialName("desktop_note") val desktopNote: String?,
    val doing: String?,
    @SerialName("in_browser") val inBrowser: Boolean,
    @SerialName("is_checking") val isChecking: Boolean,
    val main: ServiceOffer?,
    val more: List<ServiceOffer>,
    @SerialName("needs_you") val needsYou: Boolean,
    val owner: String,
    val words: String
)

@Serializable
sealed interface ServiceAction {
    @Serializable
    @SerialName("sign_in")
    data object SignIn : ServiceAction

    @Serializable
    @SerialName("switch_account")
    data object SwitchAccount : ServiceAction

    @Serializable
    @SerialName("sign_out")
    data object SignOut : ServiceAction

    @Serializable
    @SerialName("check")
    data object Check : ServiceAction

    @Serializable
    @SerialName("add_key")
    data object AddKey : ServiceAction

    @Serializable
    @SerialName("set_key")
    data class SetKey(
        val name: String
    ) : ServiceAction
}

@Serializable
data class ServiceOffer(
    val action: ServiceAction,
    val label: String
)

@Serializable
enum class SettingsPage {
    @SerialName("general") General,
    @SerialName("devices") Devices,
    @SerialName("profiles") Profiles,
    @SerialName("connectors") Connectors,
    @SerialName("skills") Skills,
    @SerialName("extensions") Extensions,
}

@Serializable
data class SettingsSummary(
    @SerialName("connectors_needs_you") val connectorsNeedsYou: Boolean,
    @SerialName("devices_needs_you") val devicesNeedsYou: Boolean,
    @SerialName("extensions_needs_you") val extensionsNeedsYou: Boolean,
    @SerialName("notify_finished") val notifyFinished: Boolean,
    @SerialName("profiles_needs_you") val profilesNeedsYou: Boolean,
    @SerialName("search_connectors") val searchConnectors: Boolean,
    @SerialName("search_devices") val searchDevices: Boolean,
    @SerialName("search_extensions") val searchExtensions: Boolean,
    @SerialName("search_profiles") val searchProfiles: Boolean,
    @SerialName("search_skills") val searchSkills: Boolean,
    @SerialName("skills_needs_you") val skillsNeedsYou: Boolean,
    @SerialName("skills_say") val skillsSay: String
)

@Serializable
data class SidebarArtifact(
    @SerialName("has_errors") val hasErrors: Boolean,
    val icon: String,
    val id: String,
    val menu: List<List<ArtifactMenuItem>>,
    val name: String
)

@Serializable
data class SidebarPage(
    val by: String?,
    @SerialName("extension_id") val extensionId: String,
    val icon: String,
    val id: String,
    @SerialName("is_pinned") val isPinned: Boolean,
    val name: String,
    val page: String?,
    val project: String?,
    val unread: UnreadTone?
)

@Serializable
data class SidebarPageGroup(
    val name: String,
    val pages: List<SidebarPage>
)

@Serializable
data class SidebarRow(
    val adopters: List<String>,
    val aloud: String,
    @SerialName("artifact_overflow") val artifactOverflow: ArtifactOverflowAction?,
    val artifacts: List<SidebarArtifact>,
    val asks: String?,
    val detail: String,
    val id: String,
    @SerialName("is_for_you") val isForYou: Boolean,
    @SerialName("is_working") val isWorking: Boolean,
    val moves: List<RowMove>,
    val pr: PullRequests?,
    @SerialName("project_icon") val projectIcon: ProjectIcon,
    @SerialName("shows_artifacts") val showsArtifacts: Boolean,
    val state: RowState,
    val thread: String,
    val title: String,
    @SerialName("total_artifacts") val totalArtifacts: Long
)

@Serializable
data class SidebarSection(
    val hides: HiddenRows?,
    val id: String,
    @SerialName("is_folded") val isFolded: Boolean,
    val name: String,
    val rows: List<SidebarRow>
)

@Serializable
data class SignInButton(
    val label: String,
    val to: String
)

@Serializable
enum class SignInMethod {
    @SerialName("subscription") Subscription,
    @SerialName("plan") Plan,
    @SerialName("key") Key,
    @SerialName("cloud") Cloud,
    @SerialName("provider") Provider,
    @SerialName("provider_oauth") ProviderOauth,
}

@Serializable
data class SkillSourceInfo(
    val aloud: String,
    val checked: String?,
    val detail: String,
    @SerialName("has_more") val hasMore: Boolean,
    @SerialName("how_many") val howMany: String,
    val icon: String,
    val id: String,
    @SerialName("is_loud") val isLoud: Boolean,
    @SerialName("is_reading") val isReading: Boolean,
    val name: String,
    @SerialName("needs_you") val needsYou: Boolean,
    @SerialName("on_count") val onCount: Long,
    @SerialName("only_for") val onlyFor: String?,
    val owner: SkillSourceOwner?,
    val search: Boolean,
    val skills: List<SkillSourceSkill>,
    @SerialName("takes_all") val takesAll: Boolean,
    val trouble: String?
)

@Serializable
enum class SkillSourceKind {
    @SerialName("connector") Connector,
    @SerialName("extension") Extension,
}

@Serializable
data class SkillSourceOwner(
    val id: String,
    val kind: SkillSourceKind,
    val label: String
)

@Serializable
data class SkillSourceSkill(
    val about: String,
    @SerialName("can_toggle") val canToggle: Boolean,
    @SerialName("cant_use") val cantUse: Boolean,
    val id: String,
    @SerialName("is_downloading") val isDownloading: Boolean,
    @SerialName("is_on") val isOn: Boolean,
    val name: String,
    @SerialName("needs_review") val needsReview: Boolean,
    val review: ReviewableSkill?,
    val says: String?,
    val sum: String?
)

@Serializable
data class SpaceInfo(
    @SerialName("device_icon") val deviceIcon: String,
    @SerialName("device_name") val deviceName: String,
    @SerialName("device_state") val deviceState: String,
    @SerialName("has_begun") val hasBegun: Boolean,
    @SerialName("is_online") val isOnline: Boolean,
    val notice: String?,
    @SerialName("picks_its_model") val picksItsModel: Boolean,
    val unavailable: String?
)

@Serializable
data class SpeechWord(
    @SerialName("heard_as") val heardAs: List<String>,
    val word: String
)

@Serializable
sealed interface Standing {
    @Serializable
    @SerialName("unpaired")
    data object Unpaired : Standing

    @Serializable
    @SerialName("connecting")
    data object Connecting : Standing

    @Serializable
    @SerialName("online")
    data object Online : Standing

    @Serializable
    @SerialName("offline")
    data class Offline(
        @SerialName("is_updating") val isUpdating: Boolean,
        val trouble: String,
        val why: String?
    ) : Standing

    @Serializable
    @SerialName("suspended")
    data class Suspended(
        val why: String
    ) : Standing

    @Serializable
    @SerialName("removed")
    data class Removed(
        val why: String
    ) : Standing

    @Serializable
    @SerialName("too_old")
    data class TooOld(
        val trouble: String,
        val why: String
    ) : Standing
}

@Serializable
data class ThreadArtifactItem(
    @SerialName("has_errors") val hasErrors: Boolean,
    val icon: String,
    val id: String,
    @SerialName("is_archived") val isArchived: Boolean,
    val menu: List<List<ArtifactMenuItem>>,
    val name: String
)

@Serializable
data class ThreadArtifactsSheet(
    val artifacts: List<ThreadArtifactItem>,
    val thread: String,
    val title: String
)

@Serializable
data class ThreadInfo(
    @SerialName("asks_to_archive") val asksToArchive: ArchiveQuestion?,
    @SerialName("can_stop") val canStop: Boolean,
    @SerialName("has_expired") val hasExpired: Boolean,
    @SerialName("in_another_project") val inAnotherProject: Boolean,
    @SerialName("is_online") val isOnline: Boolean,
    @SerialName("is_there") val isThere: Boolean,
    val menu: List<List<ThreadMenuItem>>,
    @SerialName("model_name") val modelName: String,
    val parent: String?,
    @SerialName("parent_title") val parentTitle: String?,
    val pr: PullRequests?,
    val profile: String,
    @SerialName("profile_icon") val profileIcon: String?,
    @SerialName("profile_name") val profileName: String?,
    @SerialName("profile_says") val profileSays: String?,
    @SerialName("project_icon") val projectIcon: String,
    @SerialName("project_name") val projectName: String,
    @SerialName("project_tile") val projectTile: ProjectIcon?,
    val prompt: String,
    val space: SpaceInfo?,
    val title: String,
    val top: String?,
    @SerialName("usage_says") val usageSays: String?,
    @SerialName("worker_icon") val workerIcon: String,
    @SerialName("worker_name") val workerName: String,
    @SerialName("worker_state") val workerState: String
)

@Serializable
sealed interface ThreadMenuAction {
    @Serializable
    @SerialName("stop")
    data object Stop : ThreadMenuAction

    @Serializable
    @SerialName("pin")
    data class Pin(
        val pinned: Boolean
    ) : ThreadMenuAction

    @Serializable
    @SerialName("mark_read")
    data object MarkRead : ThreadMenuAction

    @Serializable
    @SerialName("mark_unread")
    data object MarkUnread : ThreadMenuAction

    @Serializable
    @SerialName("detach")
    data object Detach : ThreadMenuAction

    @Serializable
    @SerialName("restore")
    data object Restore : ThreadMenuAction

    @Serializable
    @SerialName("archive")
    data object Archive : ThreadMenuAction

    @Serializable
    @SerialName("rename")
    data object Rename : ThreadMenuAction

    @Serializable
    @SerialName("set_goal")
    data object SetGoal : ThreadMenuAction

    @Serializable
    @SerialName("promote_to_space")
    data object PromoteToSpace : ThreadMenuAction
}

@Serializable
data class ThreadMenuItem(
    val action: ThreadMenuAction,
    val icon: String,
    val name: String
)

@Serializable
data class Todo(
    val actions: List<DeviceAction>,
    @SerialName("can_wait") val canWait: Boolean,
    val icon: String,
    @SerialName("in_browser") val inBrowser: Boolean,
    @SerialName("is_warning") val isWarning: Boolean,
    val key: String,
    @SerialName("open_devices") val openDevices: Boolean,
    val proof: List<Proof>,
    @SerialName("sign_in") val signIn: String?,
    val words: String
)

@Serializable
enum class Tone {
    @SerialName("quiet") Quiet,
    @SerialName("open") Open,
    @SerialName("failed") Failed,
    @SerialName("queued") Queued,
    @SerialName("merged") Merged,
}

@Serializable
enum class UnreadTone {
    @SerialName("bad") Bad,
    @SerialName("warn") Warn,
    @SerialName("good") Good,
    @SerialName("news") News,
}

@Serializable
data class UpdateLine(
    val aloud: String,
    val key: String,
    val logo: String,
    val name: String,
    val share: Double?,
    val stage: UpdateStage,
    val status: String,
    val version: String?
)

@Serializable
enum class UpdateMark {
    @SerialName("turning") Turning,
    @SerialName("waiting") Waiting,
}

@Serializable
enum class UpdateStage {
    @SerialName("waiting") Waiting,
    @SerialName("going") Going,
    @SerialName("done") Done,
}
