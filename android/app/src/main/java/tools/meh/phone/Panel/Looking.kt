package tools.meh.phone

import org.json.JSONObject

data class Looking(
    val panel: String,
    val asked: String = "",
    val stack: List<String> = emptyList(),
    val start: String = "",
    val isLinked: Boolean = stack.isNotEmpty(),
    val unfolded: Map<Int, List<String>> = emptyMap()
) {
    val at get() = stack.lastOrNull() ?: start
    val unfoldsAt get() = if (stack.isEmpty()) asked else ""
    val opened get() = unfolded[stack.size]
    val onScreen get() = opened ?: listOf(unfoldsAt).filter { it.isNotEmpty() }
    val kept get() = (stack + start + onScreen + unfolded.values.flatten()).toSet()

    fun unfolds(all: List<String>) = copy(unfolded = unfolded + (stack.size to all))

    fun pushes(next: String) = copy(stack = stack + next, isLinked = false)

    fun goesOnTo(next: String) = copy(stack = listOf(next), asked = "", isLinked = false, unfolded = emptyMap())

    fun arrives(up: String) = copy(start = up.ifEmpty { start }, isLinked = false)

    fun back(up: String) = if (stack.isEmpty()) copy(start = up, unfolded = emptyMap()) else copy(
        stack = stack.dropLast(1), isLinked = false, unfolded = unfolded.filterKeys { it < stack.size }
    )

    fun saved() = json(
        "panel" to panel, "asked" to asked, "stack" to stack, "start" to start, "is_linked" to isLinked,
        "unfolded" to JSONObject(unfolded.entries.associate { (depth, all) -> "$depth" to all })
    ).toString()

    companion object {
        fun of(opened: JSONObject) =
            Looking(opened.str("panel"), opened.str("asked"), listOf(opened.str("at")).filter { it.isNotEmpty() })

        fun restored(from: String): Looking {
            val saved = JSONObject(from)
            val unfolded = saved.getJSONObject("unfolded")
            return Looking(
                saved.str("panel"), saved.str("asked"), saved.strings("stack"), saved.str("start"), saved.bool("is_linked"),
                unfolded.keys().asSequence().associate { it.toInt() to unfolded.strings(it) }
            )
        }
    }
}
