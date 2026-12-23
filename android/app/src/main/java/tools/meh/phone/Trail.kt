package tools.meh.phone

import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.listSaver
import org.json.JSONObject

sealed interface Place {
    data class Thread(val id: String) : Place
    data object New : Place
    data class Settings(val route: String = "settings") : Place
    data object Notifications : Place
    data object Empty : Place

    companion object {
        fun found(place: JSONObject): Place? = when {
            place.has("thread") -> Thread(place.str("thread"))
            place.has("new_thread") || place.has("project") -> New
            place.has("notifications") -> Notifications
            place.has("profile") -> Settings("profile:" + place.str("profile"))
            place.has("settings") -> Settings(place.str("settings").lowercase())
            else -> null
        }

        fun first(gateway: Gateway): Place {
            when (val shot = gateway.shot) {
                "new" -> return New
                "settings", "themes", "usage", "profiles", "profile", "devices", "device", "about", "credits", "licenses", "speech" ->
                    return Settings(shot)
                "notifications" -> return Notifications
            }
            val rows = gateway.state.rows("sections").flatMap { it.rows("rows") }
            val title = gateway.thread ?: when (gateway.shot) {
                "live" -> "Deploy preview"
                "panel" -> "session timeout"
                else -> null
            }
            val match = title?.let { wanted ->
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
    var expanded by mutableStateOf(false)
    private var opened by mutableStateOf<JSONObject?>(null)
    var panel: JSONObject?
        get() = opened
        set(next) {
            if (next == null) expanded = false
            opened = next
            looking = next?.let(Looking::of)
        }
    var looking by mutableStateOf<Looking?>(null)
        private set

    fun looks(next: (Looking) -> Looking) {
        looking = looking?.let(next)
    }

    fun go(next: Place) {
        if (place != next) panel = null
        place = next
        atThreads = false
    }

    fun open(id: String) = go(Place.Thread(id))

    fun leave() {
        panel = null
        place = Place.New
    }

    companion object {
        val saver = listSaver<Trail, Any>(
            save = {
                val name = when (val place = it.place) {
                    is Place.Thread -> place.id
                    Place.New -> "new"
                    is Place.Settings -> "settings:" + place.route
                    Place.Notifications -> "notifications"
                    Place.Empty -> ""
                }
                val panel = it.panel?.takeUnless { p -> p.has("picture") || p.has("view") }
                val looking = it.looking?.takeIf { panel != null }?.saved()
                listOf(name, it.atThreads, it.listHidden, panel?.toString().orEmpty(), it.expanded, looking.orEmpty())
            },
            restore = {
                val place = when (val name = it[0] as String) {
                    "new" -> Place.New
                    "notifications" -> Place.Notifications
                    "" -> Place.Empty
                    else -> if (name.startsWith("settings:")) Place.Settings(name.substringAfter(':')) else Place.Thread(name)
                }
                Trail(place, it[1] as Boolean).apply {
                    listHidden = it[2] as Boolean
                    panel = (it[3] as String).takeIf(String::isNotEmpty)?.let(::JSONObject)
                    expanded = panel != null && it[4] as Boolean
                    looks { its -> (it[5] as String).takeIf(String::isNotEmpty)?.let(Looking::restored) ?: its }
                }
            }
        )
    }
}
