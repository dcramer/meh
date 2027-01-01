package tools.meh.phone

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class AccessRevoked {
    @SerialName("blocked") Blocked,
    @SerialName("removed") Removed,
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
