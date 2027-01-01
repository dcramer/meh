package tools.meh.phone

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class AccessRevoked {
    @SerialName("blocked") Blocked,
    @SerialName("removed") Removed,
}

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
enum class RowState {
    @SerialName("needs_you") NeedsYou,
    @SerialName("failed") Failed,
    @SerialName("unread") Unread,
    @SerialName("working") Working,
    @SerialName("later") Later,
    @SerialName("quiet") Quiet,
}

@Serializable
data class SignInButton(
    val label: String,
    val to: String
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
