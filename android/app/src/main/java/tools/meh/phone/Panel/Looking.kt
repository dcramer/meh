package tools.meh.phone

import org.json.JSONObject

data class Looking(
    val panel: String,
    val asked: String = "",
    val start: String = "",
    val stack: List<String> = emptyList(),
    val unfolded: Map<Int, List<String>> = emptyMap(),
    val typed: Map<Int, String> = emptyMap()
) {
    val at get() = stack.lastOrNull() ?: start
    val unfoldsAt get() = if (stack.isEmpty()) asked else ""
    val opened get() = unfolded[stack.size]
    val typedAt get() = typed[stack.size].orEmpty()
    val onScreen get() = opened ?: listOf(unfoldsAt).filter { it.isNotEmpty() }
    val kept get() = (stack + start + onScreen + unfolded.values.flatten()).toSet()
    val page get() = "$panel/${stack.size}/$at/$unfoldsAt"

    fun unfolds(all: List<String>) = copy(unfolded = unfolded + (stack.size to all))

    fun finds(words: String) = copy(typed = typed + (stack.size to words))

    fun pushes(next: String) = copy(stack = stack + next)

    fun goesOnTo(next: String) = copy(stack = listOf(next), asked = "", unfolded = emptyMap(), typed = emptyMap())

    fun isBehind(next: String) = stack.isNotEmpty() && next == (stack.dropLast(1).lastOrNull() ?: start)

    fun back() = if (stack.isEmpty()) null else copy(
        stack = stack.dropLast(1), unfolded = unfolded.filterKeys { it < stack.size },
        typed = typed.filterKeys { it < stack.size }
    )

    fun saved() = json(
        "panel" to panel, "asked" to asked, "stack" to stack, "start" to start,
        "unfolded" to JSONObject(unfolded.entries.associate { (depth, all) -> "$depth" to all }),
        "typed" to JSONObject(typed.entries.associate { (depth, words) -> "$depth" to words })
    ).toString()

    companion object {
        fun of(opened: JSONObject) = Looking(opened.str("panel"), opened.str("asked"), opened.str("at"))

        fun restored(from: String): Looking {
            val saved = JSONObject(from)
            val unfolded = saved.getJSONObject("unfolded")
            val typed = saved.getJSONObject("typed")
            return Looking(
                saved.str("panel"), saved.str("asked"), saved.str("start"), saved.strings("stack"),
                unfolded.keys().asSequence().associate { it.toInt() to unfolded.strings(it) },
                typed.keys().asSequence().associate { it.toInt() to typed.str(it) }
            )
        }
    }
}
