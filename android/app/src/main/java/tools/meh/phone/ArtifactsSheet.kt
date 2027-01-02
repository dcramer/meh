package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@Composable
internal fun ArtifactsSheet(
    sheet: ThreadArtifactsSheet,
    choose: (Place) -> Unit,
    onAction: (ArtifactMenuAction, ThreadArtifactItem) -> Unit,
    dismiss: () -> Unit
) {
    val look = LocalLook.current
    var typed by rememberSaveable(sheet.thread) { mutableStateOf("") }
    var showsArchived by rememberSaveable(sheet.thread) { mutableStateOf(false) }
    val archivedCount = sheet.artifacts.count { it.isArchived }
    val listed = if (showsArchived) sheet.artifacts else sheet.artifacts.filter { !it.isArchived }
    val showsSearch = listed.size > 8
    LaunchedEffect(showsSearch) {
        if (!showsSearch) typed = ""
    }
    val wanted = if (showsSearch) typed.trim() else ""
    val filtered = if (wanted.isEmpty()) listed else listed.filter { it.name.contains(wanted, ignoreCase = true) }

    Sheet(dismiss) {
        Text(
            sheet.title.ifEmpty { "Artifacts" },
            Modifier.padding(start = 16.dp, end = 16.dp, bottom = if (showsSearch) 10.dp else 8.dp)
                .semantics { heading() },
            style = Type.barTitle,
            color = look.text
        )
        if (showsSearch) {
            BasicTextField(
                typed,
                { typed = it },
                Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 8.dp)
                    .height(Size.row).typingGround()
                    .padding(horizontal = 12.dp).semantics { contentDescription = "Search artifacts" },
                textStyle = Type.control.copy(color = look.text),
                cursorBrush = SolidColor(look.text),
                singleLine = true,
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                decorationBox = { field ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (typed.isEmpty()) Text("Search artifacts", style = Type.control, color = look.quiet)
                        field()
                    }
                }
            )
        }
        LazyColumn(contentPadding = PaddingValues(bottom = 16.dp)) {
            if (filtered.isEmpty()) {
                item(key = "empty") {
                    Text(
                        "No matching artifacts",
                        Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                        style = Type.control,
                        color = look.quiet
                    )
                }
            }
            items(filtered, key = { "sheet-art:${it.id}" }) { item ->
                ArtifactsSheetRow(
                    item = item,
                    open = { choose(Place.Artifact(item.id, item.name)) },
                    onAction = { onAction(it, item) }
                )
            }
            if (archivedCount > 0) {
                item(key = "archived-divider") {
                    HorizontalDivider(
                        Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
                        thickness = 1.dp,
                        color = look.line
                    )
                }
                item(key = "archived-toggle") {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = 44.dp)
                            .press { showsArchived = !showsArchived }
                            .padding(horizontal = 16.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Icon(if (showsArchived) "eye-off" else "archive", Size.icon, look.quiet)
                        Text(
                            if (showsArchived) "Hide archived" else "Show archived ($archivedCount)",
                            style = Type.control,
                            color = look.quiet
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ArtifactsSheetRow(
    item: ThreadArtifactItem,
    open: () -> Unit,
    onAction: (ArtifactMenuAction) -> Unit
) {
    val look = LocalLook.current
    var menuOpen by remember(item.id) { mutableStateOf(false) }

    Row(
        Modifier.fillMaxWidth().padding(end = 6.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Row(
            Modifier
                .weight(1f)
                .heightIn(min = 44.dp)
                .press(action = open)
                .padding(start = 16.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Icon(item.icon, Size.icon, if (item.isArchived) look.faint else look.quiet)
            Text(
                item.name,
                Modifier.weight(1f),
                style = Type.threadTitle,
                color = if (item.isArchived) look.faint else look.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            if (item.isArchived) {
                Text("Archived", style = Type.note, color = look.faint)
            } else if (item.hasErrors) {
                Box(Modifier.size(6.dp).clip(CircleShape).background(look.failed))
            }
        }
        Box {
            IconButton("ellipsis", "More for ${item.name}") { menuOpen = true }
            ArtifactMenu(item.menu, menuOpen, { menuOpen = false }) { onAction(it) }
        }
    }
}
