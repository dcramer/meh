package tools.meh.phone

import org.json.JSONObject

data class Where(
    val thread: String = "",
    val panel: String = "",
    val page: String = "",
    val named: String = "",
    val project: String = ""
) {
    fun asks(what: String, vararg more: Pair<String, Any?>): JSONObject {
        val all = listOf(
            "thread" to thread,
            "panel" to panel,
            "page" to page,
            "named" to named,
            "project" to project
        )
        return json("ask" to what, *all.filter { it.second.isNotEmpty() }.toTypedArray(), *more)
    }

    companion object {
        fun of(said: JSONObject) = Where(
            said.str("thread"),
            said.str("panel"),
            said.str("page"),
            said.str("named"),
            said.str("project")
        )
    }
}

data class Step(
    val number: Int, val at: String, val asked: String = "", val unfolded: List<String>? = null, val typed: String = ""
) {
    val onScreen get() = unfolded ?: listOf(asked).filter { it.isNotEmpty() }

    fun saved() = json(
        "number" to number, "at" to at, "asked" to asked, "unfolded" to unfolded, "typed" to typed
    )

    companion object {
        private var last = 0

        fun plain(at: String) = if (at == "null") "" else at

        fun at(at: String = "", asked: String = "") = Step(++last, plain(at), asked)

        fun restored(saved: JSONObject): Step {
            val number = saved.getInt("number")
            last = maxOf(last, number)
            val unfolded = if (saved.isNull("unfolded")) null else saved.strings("unfolded")
            return Step(number, saved.str("at"), saved.str("asked"), unfolded, saved.str("typed"))
        }
    }
}

data class Looking(val where: Where, val steps: List<Step> = listOf(Step.at()), val since: String = "") {
    val now get() = steps.last()
    val id get() = steps.first().number

    private fun changes(next: (Step) -> Step) = copy(steps = steps.dropLast(1) + next(now))

    fun unfolds(all: List<String>) = changes { it.copy(unfolded = all) }

    fun finds(words: String) = changes { it.copy(typed = words) }

    fun picks(at: String) = changes { it.copy(at = at, asked = "", unfolded = null, typed = "") }

    fun pushes(next: String) = copy(steps = steps + Step.at(next))

    fun goesOnTo(next: String) =
        copy(steps = listOf(steps.first().copy(asked = "", unfolded = null, typed = ""), Step.at(next)))

    fun isBehind(next: String) = steps.size > 1 && Step.plain(next) == steps[steps.lastIndex - 1].at

    fun back() = if (steps.size == 1) null else copy(steps = steps.dropLast(1))

    fun startsOver() = Looking(where)

    fun saved() = where.asks("look", "steps" to steps.map { it.saved() }, "since" to since).toString()

    companion object {
        fun of(thread: String, opened: JSONObject) = Looking(
            Where(thread, opened.str("panel")), listOf(Step.at(opened.str("at"), opened.str("asked")))
        )

        fun restored(from: String): Looking {
            val saved = JSONObject(from)
            return Looking(Where.of(saved), saved.rows("steps").map(Step::restored), saved.str("since"))
        }
    }
}
