package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

private const val MAX_INLINE_CHIPS = 8

data class PickerItem(
    val id: String,
    val name: String,
    val selected: Boolean = false,
    val iconName: String? = null,
    val projectIcon: ProjectIcon? = null
)

@Composable
fun PickerField(
    label: String,
    text: String,
    iconName: String? = null,
    disabled: Boolean = false,
    onClick: () -> Unit
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = Size.row)
            .press(!disabled) {
                focus.clearFocus()
                onClick()
            }
            .background(look.button, RoundedCornerShape(Rounded.control))
            .padding(horizontal = 12.dp)
            .semantics { contentDescription = "$label, $text" },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (iconName != null) {
            Icon(iconName, Size.icon, look.quiet)
        }
        Text(
            text,
            Modifier.weight(1f),
            style = Type.control,
            color = if (disabled) look.faint else look.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        Icon("chevron-down", 14.dp, look.quiet)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun RemovableChips(
    items: List<PickerItem>,
    removePrefix: String,
    moreLabel: String,
    disabled: Boolean = false,
    onRemove: (String) -> Unit,
    onMore: () -> Unit
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val visible = items.take(MAX_INLINE_CHIPS)
    val hiddenCount = (items.size - visible.size).coerceAtLeast(0)
    if (visible.isEmpty()) return
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        for (item in visible) {
            Row(
                Modifier
                    .heightIn(min = 36.dp)
                    .press(!disabled) { onRemove(item.id) }
                    .background(look.button, RoundedCornerShape(Rounded.control))
                    .padding(start = 10.dp, end = 8.dp)
                    .semantics(mergeDescendants = true) {
                        contentDescription = "$removePrefix ${item.name}"
                    },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                if (item.projectIcon != null) {
                    ProjectIconView(item.projectIcon, 16.dp)
                } else if (item.iconName != null) {
                    Icon(item.iconName, 14.dp, look.quiet)
                }
                Text(
                    item.name,
                    Modifier.weight(1f, fill = false),
                    style = Type.control,
                    color = if (disabled) look.faint else look.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Icon("x", 12.dp, look.quiet)
            }
        }
        if (hiddenCount > 0) {
            Row(
                Modifier
                    .heightIn(min = 36.dp)
                    .press(!disabled) {
                        focus.clearFocus()
                        onMore()
                    }
                    .background(look.raise, RoundedCornerShape(Rounded.control))
                    .padding(horizontal = 10.dp)
                    .semantics(mergeDescendants = true) {
                        contentDescription = "Show $hiddenCount more $moreLabel"
                    },
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    "+$hiddenCount more",
                    style = Type.control,
                    color = if (disabled) look.faint else look.quiet,
                    maxLines = 1
                )
            }
        }
    }
}

@Composable
fun PickerSheet(
    title: String,
    searchPlaceholder: String,
    items: List<PickerItem>,
    showsSearch: Boolean,
    multiSelect: Boolean = true,
    disabled: Boolean = false,
    onSelect: (String) -> Unit,
    done: () -> Unit
) {
    Sheet(dismiss = done, large = true) {
        PickerSheetContent(
            title = title,
            searchPlaceholder = searchPlaceholder,
            items = items,
            showsSearch = showsSearch,
            multiSelect = multiSelect,
            disabled = disabled,
            onSelect = onSelect,
            done = done
        )
    }
}

@Composable
private fun ColumnScope.PickerSheetContent(
    title: String,
    searchPlaceholder: String,
    items: List<PickerItem>,
    showsSearch: Boolean,
    multiSelect: Boolean,
    disabled: Boolean,
    onSelect: (String) -> Unit,
    done: () -> Unit
) {
    val look = LocalLook.current
    var typed by remember { mutableStateOf("") }
    val initialSelected = remember {
        items.filter { it.selected }.map { it.id }.toSet()
    }
    val ordered = remember(items, initialSelected, multiSelect) {
        if (!multiSelect) {
            items
        } else {
            val selected = items.filter { it.id in initialSelected }
            val rest = items.filter { it.id !in initialSelected }
            selected + rest
        }
    }
    val words = typed.lowercase().split(' ').filter { it.isNotEmpty() }
    val shown = if (words.isEmpty()) {
        ordered
    } else {
        ordered.filter { item ->
            val name = item.name.lowercase()
            words.all { it in name }
        }
    }
    Row(
        Modifier.fillMaxWidth().height(Size.bar.grown),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (multiSelect) {
            Spacer(Modifier.width(80.dp))
        } else {
            Box(
                Modifier
                    .widthIn(min = 80.dp)
                    .heightIn(min = Size.row)
                    .press(action = done)
                    .padding(horizontal = 16.dp),
                Alignment.Center
            ) {
                Text("Cancel", style = Type.control, color = look.text, maxLines = 1)
            }
        }
        Text(
            title,
            Modifier.weight(1f).semantics { heading() },
            style = Type.barTitle,
            color = look.text,
            textAlign = TextAlign.Center,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        if (multiSelect) {
            Box(
                Modifier.width(80.dp).height(Size.row).press(action = done),
                Alignment.Center
            ) {
                Text("Done", style = Type.sans(Size.control, FontWeight.SemiBold), color = look.text)
            }
        } else {
            Spacer(Modifier.width(80.dp))
        }
    }
    Column(
        Modifier
            .align(Alignment.CenterHorizontally)
            .widthIn(max = 640.dp)
            .fillMaxWidth()
            .then(if (showsSearch) Modifier.fillMaxHeight(0.92f) else Modifier)
            .imePadding()
            .navigationBarsPadding()
            .padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        if (showsSearch) {
            SearchField(typed, searchPlaceholder, hasIcon = true) { typed = it }
        }
        if (shown.isEmpty()) {
            Text(
                if (words.isEmpty()) "Nothing to choose." else "No matches.",
                style = Type.control,
                color = look.quiet,
                modifier = Modifier.padding(bottom = 16.dp)
            )
            return@Column
        }
        LazyColumn(
            Modifier
                .weight(1f, fill = false)
                .padding(bottom = 16.dp)
                .outlinedGroup(),
            verticalArrangement = Arrangement.spacedBy(1.dp)
        ) {
            items(shown, key = { it.id }) { item ->
                Box(
                    Modifier
                        .press(!disabled) {
                            onSelect(item.id)
                            if (!multiSelect) done()
                        }
                        .semantics(mergeDescendants = true) {
                            if (multiSelect) {
                                role = Role.Checkbox
                                toggleableState = ToggleableState(item.selected)
                            } else {
                                selected = item.selected
                            }
                        }
                ) {
                    Panel(isSlim = true) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            if (multiSelect) {
                                Tick(if (item.selected) "all" else "none")
                            }
                            if (item.projectIcon != null) {
                                ProjectIconView(item.projectIcon, 18.dp)
                            } else if (item.iconName != null) {
                                Icon(item.iconName, Size.icon, look.quiet)
                            }
                            Text(
                                item.name,
                                Modifier.weight(1f),
                                style = Type.control,
                                color = if (disabled) look.faint else look.text,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                            if (!multiSelect && item.selected) {
                                Icon("check", 14.dp, look.text)
                            }
                        }
                    }
                }
            }
        }
    }
}
