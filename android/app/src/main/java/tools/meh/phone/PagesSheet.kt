package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
internal fun PagesSheet(gateway: Gateway, choose: (Place) -> Unit, dismiss: () -> Unit) {
    val look = LocalLook.current
    var typed by rememberSaveable { mutableStateOf("") }
    val showsSearch = gateway.allPagesCount > 8
    LaunchedEffect(showsSearch) {
        if (!showsSearch) typed = ""
    }
    val wanted = if (showsSearch) typed.trim() else ""
    val groups = gateway.pageGroups.mapNotNull { group ->
        val name = group.str("name")
        val pages = group.rows("pages").filter { page ->
            wanted.isEmpty() || "${page.str("name")} ${page.str("by")} $name".contains(wanted, ignoreCase = true)
        }
        if (pages.isEmpty()) null else name to pages
    }
    val globalArtifacts = gateway.globalArtifacts.filter { item ->
        wanted.isEmpty() || "${item.str("name")} global artifacts".contains(wanted, ignoreCase = true)
    }

    Sheet(dismiss) {
        Text(
            "Pages",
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
                    .height(Size.row).background(look.raise3, RoundedCornerShape(Rounded.control))
                    .padding(horizontal = 12.dp).semantics { contentDescription = "Search pages" },
                textStyle = Type.control.copy(color = look.text),
                cursorBrush = SolidColor(look.text),
                singleLine = true,
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                decorationBox = { field ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (typed.isEmpty()) Text("Search pages", style = Type.control, color = look.quiet)
                        field()
                    }
                }
            )
        }
        LazyColumn(contentPadding = PaddingValues(bottom = 16.dp)) {
            if (groups.isEmpty() && globalArtifacts.isEmpty()) {
                item(key = "empty") {
                    Text(
                        "No matches.",
                        Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                        style = Type.control,
                        color = look.quiet
                    )
                }
            }
            groups.forEachIndexed { index, (name, pages) ->
                item(key = "group:$name") {
                    Text(
                        name,
                        Modifier.padding(
                            start = 16.dp,
                            end = 16.dp,
                            top = if (index == 0) 4.dp else 14.dp,
                            bottom = 4.dp
                        ).semantics { heading() },
                        style = Type.sans(Size.note, FontWeight.SemiBold),
                        color = look.quiet
                    )
                }
                items(pages, key = { "sheet-page:${it.str("id")}" }) { page ->
                    PagesSheetRow(
                        page = page,
                        open = {
                            page.obj("place")?.let(Place::found)?.let(choose)
                        },
                        togglePin = {
                            val ext = page.str("extension")
                            val named = page.str("page").ifEmpty { null }
                            gateway.pinPage(ext, named, !page.bool("pinned"))
                        }
                    )
                }
            }
            if (globalArtifacts.isNotEmpty()) {
                item(key = "group:global-artifacts") {
                    Text(
                        "Global artifacts",
                        Modifier.padding(
                            start = 16.dp,
                            end = 16.dp,
                            top = if (groups.isEmpty()) 4.dp else 14.dp,
                            bottom = 4.dp
                        ).semantics { heading() },
                        style = Type.sans(Size.note, FontWeight.SemiBold),
                        color = look.quiet
                    )
                }
                items(globalArtifacts, key = { "sheet-artifact:${it.str("id")}" }) { item ->
                    val id = item.str("id")
                    val name = item.str("name").ifEmpty { "Artifact" }
                    val icon = item.str("icon").ifEmpty { "layout-grid" }
                    val pinned = item.bool("pinned")
                    val ver = item.optInt("version", 0).takeIf { it > 0 }?.let { "v$it" }.orEmpty()
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .press { choose(Place.Artifact(id, name)) }
                            .padding(horizontal = 16.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Icon(icon, size = Size.markColumn, color = look.quiet)
                        Text(
                            name,
                            Modifier.weight(1f),
                            style = Type.threadTitle,
                            color = look.text,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                        Text(
                            if (pinned) "Pinned" else ver,
                            style = Type.note,
                            color = look.quiet
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PagesSheetRow(page: JSONObject, open: () -> Unit, togglePin: () -> Unit) {
    val look = LocalLook.current
    val name = page.str("name")
    val by = page.str("by")
    val pinned = page.bool("pinned")
    val unread = page.str("unread")
    val pinLabel = "${if (pinned) "Unpin" else "Pin"} $name"

    Row(
        Modifier.fillMaxWidth().padding(end = 6.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = Size.row.grown)
                .press(action = open)
                .padding(start = 16.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Box(Modifier.size(Size.projectTile), contentAlignment = Alignment.Center) {
                Box(Modifier.size(Size.markColumn), contentAlignment = Alignment.Center) {
                    Icon(page.str("icon"), Size.markColumn, look.quiet)
                    if (unread.isNotEmpty()) {
                        Box(
                            Modifier.align(Alignment.TopEnd)
                                .offset(x = 2.dp, y = (-2).dp)
                                .size(9.dp)
                                .background(look.pop, CircleShape),
                            contentAlignment = Alignment.Center
                        ) {
                            Box(Modifier.size(6.dp).background(look.pageUnread(unread), CircleShape))
                        }
                    }
                }
            }
            if (LocalDensity.current.isLargeText) {
                Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
                    Text(name, style = Type.threadTitle, color = look.text)
                    if (by.isNotEmpty()) Text(by, style = Type.besideTitle, color = look.quiet)
                }
            } else {
                Row(
                    Modifier.weight(1f),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        name,
                        Modifier.weight(1f, fill = false),
                        style = Type.threadTitle,
                        color = look.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    if (by.isNotEmpty()) {
                        Text(
                            by,
                            style = Type.besideTitle,
                            color = look.quiet,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            }
        }
        Box(
            Modifier.size(Size.row)
                .press(action = togglePin)
                .semantics {
                    contentDescription = pinLabel
                    if (pinned) selected = true
                },
            contentAlignment = Alignment.Center
        ) {
            Icon(
                if (pinned) "pinned" else "pin",
                Size.icon,
                if (pinned) look.text else look.quiet
            )
        }
    }
}
