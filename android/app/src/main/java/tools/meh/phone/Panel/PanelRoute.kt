package tools.meh.phone

import org.json.JSONObject

data class Where(
    val thread: String = "",
    val panel: String = "",
    val artifact: String = "",
    val extension: String = "",
    val page: String = "",
    val named: String = "",
    val project: String = ""
) {
    fun asks(what: String, vararg more: Pair<String, Any?>): JSONObject {
        val all = listOf(
            "thread" to thread,
            "panel" to panel,
            "artifact" to artifact,
            "extension" to extension,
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
            said.str("artifact"),
            said.str("extension"),
            said.str("page"),
            said.str("named"),
            said.str("project")
        )
    }
}

data class Step(
    val number: Int,
    val at: String,
    val asked: String = "",
    val unfolded: List<String>? = null,
    val typed: String = "",
    val where: Where? = null,
    val fromPage: String = ""
) {
    val onScreen get() = unfolded ?: listOf(asked).filter { it.isNotEmpty() }

    fun saved() = json(
        "number" to number,
        "at" to at,
        "asked" to asked,
        "unfolded" to unfolded,
        "typed" to typed,
        "where" to where?.asks("where"),
        "from_page" to fromPage
    )

    companion object {
        private var last = 0

        fun plain(at: String) = if (at == "null") "" else at

        fun at(at: String = "", asked: String = "", where: Where? = null, fromPage: String = "") =
            Step(++last, plain(at), asked, where = where, fromPage = fromPage)

        fun restored(saved: JSONObject): Step {
            val number = saved.getInt("number")
            last = maxOf(last, number)
            val unfolded = if (saved.isNull("unfolded")) null else saved.strings("unfolded")
            val where = saved.obj("where")?.let(Where::of)
            return Step(
                number,
                saved.str("at"),
                saved.str("asked"),
                unfolded,
                saved.str("typed"),
                where,
                saved.str("from_page")
            )
        }
    }
}

data class Looking(val where: Where, val steps: List<Step> = listOf(Step.at()), val since: String = "") {
    val now get() = steps.last()
    val id get() = steps.first().number
    val currentPlace get() = now.where ?: where

    private fun changes(next: (Step) -> Step) = copy(steps = steps.dropLast(1) + next(now))

    fun unfolds(all: List<String>) = changes { it.copy(unfolded = all) }

    fun finds(words: String) = changes { it.copy(typed = words) }

    fun picks(at: String) = changes { it.copy(at = at, asked = "", unfolded = null, typed = "") }

    fun pushes(next: String) = copy(steps = bounded(steps + Step.at(next, where = now.where)))

    fun pushesDestination(page: String, at: String, fromTitle: String): Looking {
        val base = currentPlace
        if (base.page.isEmpty()) return this
        val target = Where(page = base.page, named = page, project = base.project)
        val crossPage = target.named != base.named
        val fromPage = if (crossPage) fromTitle.trim() else ""
        return copy(steps = bounded(steps + Step.at(at, where = target, fromPage = fromPage)))
    }

    fun goesOnTo(next: String) =
        copy(steps = listOf(steps.first().copy(asked = "", unfolded = null, typed = ""), Step.at(next)))

    fun isBehind(next: String) = steps.size > 1 &&
        (steps[steps.lastIndex - 1].where ?: where) == currentPlace &&
        Step.plain(next) == steps[steps.lastIndex - 1].at

    fun ancestorIndex(next: String): Int? {
        val plain = Step.plain(next)
        val place = currentPlace
        for (i in steps.lastIndex - 1 downTo 0) {
            if ((steps[i].where ?: where) == place && steps[i].at == plain) return i
        }
        return null
    }

    fun popTo(index: Int) = copy(steps = steps.take(index + 1))

    fun back() = if (steps.size == 1) null else copy(steps = steps.dropLast(1))

    fun startsOver() = Looking(where)

    fun saved() = where.asks("look", "steps" to steps.map { it.saved() }, "since" to since).toString()

    companion object {
        private const val MAX_STEPS = 32

        private fun bounded(all: List<Step>): List<Step> {
            if (all.size <= MAX_STEPS) return all
            return listOf(all.first()) + all.takeLast(MAX_STEPS - 1)
        }

        fun of(thread: String, opened: JSONObject) = Looking(
            Where(thread, opened.str("panel")), listOf(Step.at(opened.str("at"), opened.str("asked")))
        )

        fun restored(from: String): Looking {
            val saved = JSONObject(from)
            val steps = bounded(saved.rows("steps").map(Step::restored))
            return Looking(Where.of(saved), steps.ifEmpty { listOf(Step.at()) }, saved.str("since"))
        }
    }
}
