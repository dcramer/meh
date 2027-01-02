package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

data class ArtifactSettingsTarget(val id: String, val name: String, val icon: String?)

@Composable
internal fun ArtifactSettingsSheet(
    gateway: Gateway,
    initialName: String,
    initialIcon: String?,
    dismiss: () -> Unit,
    onSave: (name: String?, iconChanged: Boolean, icon: String?) -> Unit
) {
    val look = LocalLook.current
    val baselineName = remember { initialName.trim() }
    val baselineIcon = remember {
        initialIcon?.trim()?.takeIf { it.isNotEmpty() && it != "layout-grid" }
    }
    var name by remember { mutableStateOf(initialName) }
    var selectedIcon by remember { mutableStateOf(baselineIcon) }
    val trimmed = name.trim()
    val nameChanged = trimmed != baselineName
    val iconChanged = selectedIcon != baselineIcon
    val canSave = trimmed.isNotEmpty() && (nameChanged || iconChanged)
    val glyphs = gateway.view.artifactGlyphs
    val focus = remember { FocusRequester() }

    fun submit() {
        if (!canSave) return
        onSave(if (nameChanged) trimmed else null, iconChanged, selectedIcon)
        dismiss()
    }

    Sheet(dismiss = dismiss, large = true) {
        Row(
            Modifier.fillMaxWidth().height(Size.bar.grown),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Box(
                Modifier
                    .widthIn(min = 80.dp)
                    .heightIn(min = Size.row)
                    .press(action = dismiss)
                    .padding(horizontal = 16.dp),
                Alignment.CenterStart
            ) {
                Text("Cancel", style = Type.control, color = look.text, maxLines = 1)
            }
            Text(
                "Artifact settings",
                Modifier.weight(1f).semantics { heading() },
                style = Type.barTitle,
                color = look.text,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Box(
                Modifier
                    .widthIn(min = 80.dp)
                    .heightIn(min = Size.row)
                    .press(canSave) { submit() }
                    .padding(horizontal = 16.dp),
                Alignment.CenterEnd
            ) {
                Text(
                    "Save",
                    style = Type.control,
                    color = if (canSave) look.text else look.faint,
                    maxLines = 1
                )
            }
        }
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier
                    .widthIn(max = 440.dp)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .imePadding()
                    .navigationBarsPadding()
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp)
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("Name", style = Type.note, color = look.quiet)
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Box(
                            Modifier
                                .size(44.dp)
                                .clip(RoundedCornerShape(Rounded.control))
                                .background(look.raise)
                                .outlined(RoundedCornerShape(Rounded.control)),
                            contentAlignment = Alignment.Center
                        ) {
                            Icon(selectedIcon ?: "layout-grid", 20.dp, look.text)
                        }
                        BasicTextField(
                            value = name,
                            onValueChange = { name = it },
                            modifier = Modifier
                                .weight(1f)
                                .typingGround()
                                .padding(12.dp)
                                .focusRequester(focus)
                                .semantics { contentDescription = "Name" },
                            singleLine = true,
                            textStyle = Type.control.copy(color = look.text),
                            cursorBrush = SolidColor(look.text),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(onDone = { submit() }),
                            decorationBox = { field ->
                                Box {
                                    if (name.isEmpty()) Text("Name", style = Type.control, color = look.quiet)
                                    field()
                                }
                            }
                        )
                    }
                }
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text("Icon", Modifier.weight(1f), style = Type.note, color = look.quiet)
                        if (selectedIcon != null) {
                            Box(
                                Modifier
                                    .heightIn(min = 32.dp)
                                    .press { selectedIcon = null }
                                    .padding(horizontal = 8.dp),
                                contentAlignment = Alignment.Center
                            ) {
                                Text("Reset", style = Type.note, color = look.quiet)
                            }
                        }
                    }
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(Rounded.card))
                            .background(look.raise)
                            .outlined(RoundedCornerShape(Rounded.card))
                            .padding(6.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        glyphs.chunked(6).forEach { row ->
                            Row(
                                Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                row.forEach { glyph ->
                                    val isSelected = selectedIcon == glyph
                                    Box(
                                        Modifier
                                            .weight(1f)
                                            .heightIn(min = 44.dp)
                                            .clip(RoundedCornerShape(Rounded.control))
                                            .background(if (isSelected) look.pick else Color.Transparent)
                                            .press { selectedIcon = if (isSelected) null else glyph }
                                            .semantics {
                                                contentDescription = glyph.replace('-', ' ')
                                                if (isSelected) selected = true
                                            },
                                        contentAlignment = Alignment.Center
                                    ) {
                                        Icon(glyph, 18.dp, if (isSelected) look.text else look.quiet)
                                    }
                                }
                                repeat(6 - row.size) {
                                    Spacer(Modifier.weight(1f))
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    LaunchedEffect(Unit) {
        if (gateway.shot == null) focus.requestFocus()
    }
}
