package tools.meh.phone

import androidx.compose.runtime.*
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private fun groupsOf(item: JSONObject, key: String): List<List<JSONObject>> {
    val groups = item.optJSONArray(key) ?: return emptyList()
    return List(groups.length()) { at ->
        val group = groups.getJSONArray(at)
        List(group.length()) { group.getJSONObject(it) }
    }
}

@Composable
fun ArtifactMenu(of: JSONObject, expanded: Boolean, dismiss: () -> Unit, run: (JSONObject) -> Unit) {
    val groups = remember(expanded) { groupsOf(of, "menu") }
    Menu(expanded, dismiss) {
        var opened by remember { mutableStateOf<String?>(null) }
        val submenu = groups.flatten().firstOrNull { it.has("inside") && it.str("name") == opened }
        if (submenu != null) {
            MenuChoice(submenu.str("name"), icon = { Icon("chevron-left", 16.dp) }) { opened = null }
            MenuLine()
        }
        val shown = if (submenu == null) groups else groupsOf(submenu, "inside")
        shown.forEachIndexed { at, group ->
            if (at > 0) MenuLine()
            for (item in group) {
                val hasMore = item.has("inside")
                MenuChoice(
                    item.str("name"),
                    isDanger = item.bool("danger"),
                    hasMore = hasMore,
                    icon = { Icon(item.str("icon"), 16.dp) }
                ) {
                    if (hasMore) {
                        opened = item.str("name")
                    } else {
                        dismiss()
                        run(item)
                    }
                }
            }
        }
    }
}
