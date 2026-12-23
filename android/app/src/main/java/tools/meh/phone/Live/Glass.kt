package tools.meh.phone

import android.graphics.Path
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Rect
import org.json.JSONArray
import org.json.JSONObject

internal enum class Mode(val icon: String, val label: String) {
    Observe("eye", "Observe"),
    Annotate("message-square-plus", "Annotate"),
    Interact("mouse-pointer-2", "Interact");

    val id = name.lowercase()

    companion object {
        fun of(id: String) = entries.first { it.id == id }
    }
}

internal data class NoteLine(val role: String, val name: String)

internal class Glass(private val asks: (JSONObject) -> JSONObject?) {
    var drawn: JSONObject? = null
        private set
    var mode by mutableStateOf(Mode.Observe)
        private set
    var modes by mutableStateOf(emptyList<Mode>())
        private set
    var looks by mutableStateOf(false)
        private set
    var canFollow by mutableStateOf(true)
        private set
    var follows by mutableStateOf(true)
        private set
    var seesAll by mutableStateOf(false)
        private set
    var above by mutableStateOf(emptyList<String>())
        private set
    var sees by mutableStateOf<Rect?>(null)
        private set
    var note by mutableStateOf<NoteLine?>(null)
        private set
    var unsaid = ""
        private set

    fun does(what: String, vararg with: Pair<String, Any?>): JSONObject? {
        val now = asks(json("do" to what, *with)) ?: return null
        drawn = now
        mode = Mode.of(now.str("mode"))
        modes = now.strings("modes").map(Mode::of)
        looks = now.bool("looks")
        canFollow = now.bool("can_follow")
        follows = now.bool("follows")
        seesAll = now.bool("sees_all")
        above = now.strings("above")
        sees = now.obj("sees")?.let {
            val (x, y) = it.float("x") to it.float("y")
            Rect(x, y, x + it.float("width"), y + it.float("height"))
        }
        val its = now.obj("note")
        unsaid = its?.str("text").orEmpty()
        note = its?.let { NoteLine(it.str("role"), it.str("name")) }
        return now
    }
}

internal fun JSONObject.float(key: String) = getDouble(key).toFloat()

internal fun JSONObject.outlines(key: String, by: Float, into: Path = Path()): Path {
    val shapes = optJSONArray(key) ?: return into
    for (at in 0 until shapes.length()) into.adds(shapes.getJSONArray(at), by)
    return into
}

internal fun Path.adds(shape: JSONArray, by: Float) {
    for (at in 0 until shape.length()) {
        val corner = shape.getJSONArray(at)
        val (x, y) = corner.getDouble(0).toFloat() * by to corner.getDouble(1).toFloat() * by
        if (at == 0) moveTo(x, y) else lineTo(x, y)
    }
    close()
}
