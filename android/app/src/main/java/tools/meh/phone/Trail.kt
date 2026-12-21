package tools.meh.phone

import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.listSaver
import org.json.JSONObject

sealed interface Place {
    data class Thread(val id: String) : Place
    data object New : Place
    data object Settings : Place
    data object Notifications : Place
    data object Empty : Place

    companion object {
        fun found(place: JSONObject): Place? = when {
            place.has("thread") -> Thread(place.str("thread"))
            place.has("new_thread") || place.has("project") -> New
            place.has("notifications") -> Notifications
            place.has("settings") || place.has("profile") || place.has("usage") -> Settings
            else -> null
        }

        fun first(gateway: Gateway): Place {
            when (gateway.shot) {
                "new" -> return New
                "settings" -> return Settings
                "notifications" -> return Notifications
            }
            val rows = gateway.state.rows("sections").flatMap { it.rows("rows") }
            val match = gateway.thread?.let { wanted ->
                rows.find { it.str("thread") == wanted || it.str("title").contains(wanted, ignoreCase = true) }
            }
            val first = match?.str("thread") ?: gateway.needsYou.firstOrNull() ?: rows.firstOrNull()?.str("thread")
            return first?.let(::Thread) ?: Empty
        }
    }
}

class Trail(initial: Place, drawer: Boolean) {
    var place by mutableStateOf(initial)
        private set
    val thread get() = (place as? Place.Thread)?.id
    var atThreads by mutableStateOf(drawer)
    var listHidden by mutableStateOf(!drawer)
    var panel by mutableStateOf<String?>(null)

    fun go(next: Place) {
        if (place != next) panel = null
        place = next
        atThreads = false
    }

    fun open(id: String) = go(Place.Thread(id))

    companion object {
        val saver = listSaver<Trail, Any>(
            save = {
                val name = when (val place = it.place) {
                    is Place.Thread -> place.id
                    Place.New -> "new"
                    Place.Settings -> "settings"
                    Place.Notifications -> "notifications"
                    Place.Empty -> ""
                }
                listOf(name, it.atThreads, it.listHidden, it.panel.orEmpty())
            },
            restore = {
                val place = when (val name = it[0] as String) {
                    "new" -> Place.New
                    "settings" -> Place.Settings
                    "notifications" -> Place.Notifications
                    "" -> Place.Empty
                    else -> Place.Thread(name)
                }
                Trail(place, it[1] as Boolean).apply {
                    listHidden = it[2] as Boolean
                    panel = (it[3] as String).ifEmpty { null }
                }
            }
        )
    }
}
