package tools.meh.phone

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.listSaver
import org.json.JSONObject

private val ofTheList = listOf("overview", "things", "thing")

sealed interface Place {
    data class Thread(val id: String) : Place
    data object New : Place
    data class Settings(val route: String = "settings") : Place
    data object Notifications : Place
    data class Page(val of: Where) : Place
    data object Empty : Place

    companion object {
        fun found(place: JSONObject): Place? = when {
            place.has("page") -> Page(Where.of(place))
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
                "page" -> return Page(Where(page = gateway.shotPanel.orEmpty()))
            }
            val rows = gateway.state.rows("sections").flatMap { it.rows("rows") }
            val title = gateway.thread ?: when (gateway.shot) {
                "live" -> "Deploy preview"
                "panel" -> if (gateway.shotPanel in ofTheList) "Renew sessions" else "session timeout"
                else -> null
            }
            val match = title?.let { wanted ->
                rows.find { it.str("thread") == wanted || it.str("title").contains(wanted, ignoreCase = true) }
            }
            val last = gateway.last
            val anywhere = title?.takeIf { match == null }?.let { wanted ->
                val threads = gateway.state.obj("threads")
                threads?.keys()?.asSequence()?.find { threads.obj(it)?.str("title").orEmpty().contains(wanted, ignoreCase = true) }
            }
            if (match == null && anywhere == null && last != null) return if (last.isNull("thread")) New else Thread(last.str("thread"))
            val first = match?.str("thread") ?: anywhere ?: gateway.needsYou.firstOrNull() ?: rows.firstOrNull()?.str("thread")
            return first?.let(::Thread) ?: Empty
        }
    }
}

data class PanelAt(
    val one: JSONObject? = null, val isAll: Boolean = false, val typed: String = "", val atLeast: Int = 0
) {
    fun saved() = json("one" to one, "is_all" to isAll, "typed" to typed, "at_least" to atLeast).toString()

    companion object {
        fun restored(from: String): PanelAt {
            val saved = JSONObject(from)
            return PanelAt(saved.obj("one"), saved.bool("is_all"), saved.str("typed"), saved.optInt("at_least"))
        }
    }
}

class Trail(initial: Place, drawer: Boolean) {
    var page by mutableStateOf((initial as? Place.Page)?.of?.let { Looking(it) })
        private set
    var place by mutableStateOf(initial)
        private set
    val thread get() = (place as? Place.Thread)?.id
    var atThreads by mutableStateOf(drawer)
    var listHidden by mutableStateOf(!drawer)
    var expanded by mutableStateOf(false)
    var panel by mutableStateOf<PanelAt?>(null)
        private set
    var looking by mutableStateOf<Looking?>(null)
        private set
    var listAt by mutableStateOf(LazyListState())
        private set
    var allAt by mutableStateOf(LazyListState())
        private set
    val panelPage: String
        get() {
            val one = panel?.one ?: return if (panel?.isAll == true) "all" else "list"
            return looking?.run { "look ${now.number}" } ?: one.toString()
        }

    fun looks(next: (Looking) -> Looking) {
        looking = looking?.let(next)
    }

    val hasPageBehind get() = page != null && place !is Place.Page

    fun looksInPage(next: (Looking) -> Looking) {
        page = page?.let(next)
    }

    fun opensFromPage(id: String) {
        val from = page
        open(id)
        page = from
    }

    fun backToPage() {
        val from = page ?: return
        go(Place.Page(from.where))
        page = from
    }

    fun lists() = shows(PanelAt())

    fun listsAll() {
        allAt = LazyListState()
        shows(PanelAt(isAll = true))
    }

    fun finds(typed: String) {
        val now = panel ?: return
        val isSame = now.typed.trim() == typed.trim()
        if (!isSame) allAt = LazyListState()
        panel = now.copy(typed = typed, atLeast = if (isSame) now.atLeast else 0)
    }

    fun wantsOlder(atLeast: Int) {
        panel = panel?.copy(atLeast = atLeast)
    }

    fun opens(one: JSONObject) = shows((panel ?: PanelAt()).copy(one = one))

    private fun shows(next: PanelAt) {
        panel = next
        val one = next.one?.takeUnless { it.str("panel") == "screen" || it.has("thing") }
        looking = one?.let { Looking.of(thread.orEmpty(), it) }
    }

    fun back() {
        val now = panel ?: return
        val before = looking?.back()
        when {
            before != null -> looking = before
            now.one != null -> shows(now.copy(one = null))
            now.isAll -> lists()
            else -> closePanel()
        }
    }

    fun opensForShot(which: String?, listed: JSONObject) {
        val panel = listed.rows("panels").find { it.str("panel") == which }
        val thing = listed.rows("things").mapNotNull { row -> row.asPanel() }.firstOrNull { it.has("thing") }
        when {
            which == "things" -> listsAll()
            which == "thing" -> thing?.let(::opens)
            panel != null -> opens(panel)
        }
    }

    fun closePanel() {
        panel = null
        looking = null
        expanded = false
        listAt = LazyListState()
    }

    fun go(next: Place) {
        val isAnother = place != next
        if (isAnother) closePanel()
        if (next !is Place.Page) page = null else if (isAnother) page = Looking(next.of)
        place = next
        atThreads = false
    }

    fun open(id: String) = go(Place.Thread(id))

    fun leave() {
        closePanel()
        page = null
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
                    is Place.Page -> "page"
                    Place.Empty -> ""
                }
                val panel = it.panel?.saved().orEmpty()
                listOf(name, it.atThreads, it.listHidden, panel, it.expanded, it.looking?.saved().orEmpty(), it.page?.saved().orEmpty()) +
                    listOf(it.listAt, it.allAt).flatMap { at -> listOf(at.firstVisibleItemIndex, at.firstVisibleItemScrollOffset) }
            },
            restore = restore@{
                if (it.size != 11) return@restore null
                val page = (it[6] as String).takeIf(String::isNotEmpty)?.let(Looking::restored)
                val place = when (val name = it[0] as String) {
                    "new" -> Place.New
                    "notifications" -> Place.Notifications
                    "page" -> page?.let { its -> Place.Page(its.where) } ?: Place.New
                    "" -> Place.Empty
                    else -> if (name.startsWith("settings:")) Place.Settings(name.substringAfter(':')) else Place.Thread(name)
                }
                Trail(place, it[1] as Boolean).apply {
                    listHidden = it[2] as Boolean
                    panel = (it[3] as String).takeIf(String::isNotEmpty)?.let(PanelAt::restored)
                    looking = (it[5] as String).takeIf(String::isNotEmpty)?.let(Looking::restored)
                    expanded = it[4] as Boolean
                    this.page = page
                    listAt = LazyListState(it[7] as Int, it[8] as Int)
                    allAt = LazyListState(it[9] as Int, it[10] as Int)
                }
            }
        )
    }
}
