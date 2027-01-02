package tools.meh.phone

import androidx.compose.runtime.*
import androidx.compose.ui.unit.dp
import org.json.JSONObject

internal fun ArtifactMenuAction.command(): JSONObject? = when (this) {
    is ArtifactMenuAction.Pin -> json("do" to "pin", "pinned" to pinned)
    is ArtifactMenuAction.MoveTo -> json("do" to "move", "thread" to thread)
    ArtifactMenuAction.Archive -> json("do" to "archive")
    ArtifactMenuAction.Restore -> json("do" to "restore")
    ArtifactMenuAction.Open, ArtifactMenuAction.Ask, ArtifactMenuAction.Rename, ArtifactMenuAction.Settings,
    ArtifactMenuAction.ShowHistory,
    ArtifactMenuAction.ViewSource, ArtifactMenuAction.ExportHtml, ArtifactMenuAction.Reload,
    ArtifactMenuAction.PauseInspection, ArtifactMenuAction.ResumeInspection, ArtifactMenuAction.Delete,
    is ArtifactMenuAction.OpenExtension, is ArtifactMenuAction.OpenThread, is ArtifactMenuAction.Submenu -> null
}

@Composable
internal fun ArtifactMenu(
    menu: List<List<ArtifactMenuItem>>, expanded: Boolean, dismiss: () -> Unit, run: (ArtifactMenuAction) -> Unit
) {
    val groups = remember(expanded) { menu }
    Menu(expanded, dismiss) {
        var opened by remember { mutableStateOf<String?>(null) }
        val submenu = groups.flatten().firstOrNull { it.name == opened && it.action is ArtifactMenuAction.Submenu }
        val inside = (submenu?.action as? ArtifactMenuAction.Submenu)?.groups
        if (submenu != null && inside != null) {
            MenuChoice(submenu.name, icon = { Icon("chevron-left", 16.dp) }) { opened = null }
            MenuLine()
        }
        (inside ?: groups).forEachIndexed { at, group ->
            if (at > 0) MenuLine()
            for (item in group) {
                val hasMore = item.action is ArtifactMenuAction.Submenu
                MenuChoice(
                    item.name,
                    isDanger = item.isDestructive,
                    hasMore = hasMore,
                    icon = { Icon(item.icon, 16.dp) }
                ) {
                    if (hasMore) {
                        opened = item.name
                    } else {
                        dismiss()
                        run(item.action)
                    }
                }
            }
        }
    }
}
