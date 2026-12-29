package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size as DrawSize
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
internal fun DeviceLoadSection(load: JSONObject, openThread: (String) -> Unit) {
    val look = LocalLook.current
    val meters = load.rows("meters")
    if (meters.isEmpty()) return
    val deviceId = load.str("device")
    var chosen by remember(deviceId) { mutableStateOf<String?>(null) }
    val selectedKind = chosen ?: load.str("opens_on")
    val pane = load.obj(selectedKind)
    val hasReport = !load.isNull("cpu") || !load.isNull("memory") || !load.isNull("disk")

    Column(verticalArrangement = Arrangement.spacedBy(24.dp)) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom) {
                Text(
                    "Load",
                    Modifier.semantics { heading() },
                    style = Type.heading,
                    color = look.text
                )
                Spacer(Modifier.weight(1f))
                if (!load.isNull("beside")) {
                    Text(load.str("beside"), style = Type.control, color = look.quiet, maxLines = 1)
                }
            }
            Column(
                Modifier
                    .fillMaxWidth()
                    .background(look.raise, RoundedCornerShape(Rounded.popup))
                    .padding(6.dp)
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    for (meter in meters) {
                        val kind = meter.str("kind")
                        MeterSegment(
                            meter = meter,
                            isOld = load.bool("is_old"),
                            isSelected = hasReport && selectedKind == kind,
                            isInteractive = hasReport,
                            modifier = Modifier.weight(1f)
                        ) { chosen = kind }
                    }
                }
                if (hasReport) {
                    Box(Modifier.padding(start = 10.dp, end = 10.dp, top = 14.dp, bottom = 8.dp)) {
                        pane?.let { if (selectedKind == "disk") DiskPaneView(it) else DayPaneView(it) }
                    }
                } else if (!load.isNull("why_none")) {
                    Text(
                        load.str("why_none"),
                        Modifier.padding(start = 10.dp, end = 10.dp, top = 14.dp, bottom = 8.dp),
                        style = Type.control,
                        color = look.quiet
                    )
                }
            }
        }
        if (load.bool("has_threads") && pane != null) {
            val lines = pane.rows("threads")
            RowGroup(pane.str("heading")) {
                if (lines.isEmpty()) {
                    Panel { Text(pane.str("none"), style = Type.control, color = look.quiet) }
                } else {
                    for (line in lines) {
                        LoadThreadRow(line) { openThread(line.str("thread")) }
                    }
                }
            }
        }
    }
}

@Composable
internal fun DeviceCleanedSection(cleaned: JSONObject, openThread: (String) -> Unit) {
    val look = LocalLook.current
    val lines = cleaned.rows("threads")
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom) {
            Text(
                "Cleaned up",
                Modifier.semantics { heading() },
                style = Type.heading,
                color = look.text
            )
            Spacer(Modifier.weight(1f))
            Text(cleaned.str("freed"), style = Type.control, color = look.quiet, maxLines = 1)
        }
        SettingsGroup {
            for (line in lines) {
                LoadThreadRow(line) { openThread(line.str("thread")) }
            }
        }
    }
}

@Composable
private fun MeterSegment(
    meter: JSONObject,
    isOld: Boolean,
    isSelected: Boolean,
    isInteractive: Boolean,
    modifier: Modifier,
    onSelect: () -> Unit
) {
    val look = LocalLook.current
    val ground = if (!isSelected) Color.Transparent else if (look.isDark) look.raise3 else look.ink
    val track = if (isSelected == look.isDark) look.bar else look.raise3
    val fill = if (meter.bool("is_short")) look.text else look.quiet
    val percent = meter.optInt("percent", 0).coerceIn(0, 100) / 100f
    val animated by animateFloatAsState(
        percent,
        tween(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    )
    val base = modifier
        .clip(RoundedCornerShape(Rounded.control))
        .background(ground)
        .let { if (isInteractive) it.press(action = onSelect) else it }
        .semantics { selected = isSelected }
        .padding(horizontal = 10.dp, vertical = 8.dp)
    Column(base, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Text(
                meter.str("name"),
                style = Type.note,
                color = if (isSelected) look.text else look.quiet,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            if (meter.bool("needs_you")) StateMark("needs_you")
        }
        val value = meter.str("value").ifEmpty { "—" }
        Text(
            value,
            style = Type.sans(Size.control, FontWeight.SemiBold),
            color = if (isOld) look.quiet else look.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        Box(
            Modifier
                .fillMaxWidth()
                .height(5.dp)
                .alpha(if (isOld) 0.6f else 1f)
                .background(track, CircleShape)
        ) {
            if (animated > 0f) {
                Spacer(
                    Modifier
                        .fillMaxWidth(animated.coerceAtLeast(0.04f))
                        .fillMaxHeight()
                        .background(fill, CircleShape)
                )
            }
        }
        Text(
            meter.str("note").ifEmpty { " " },
            style = Type.note,
            color = look.quiet,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun DayPaneView(pane: JSONObject) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        BesideOrBelow(
            spacing = 8.dp,
            first = { Text(pane.str("title"), style = Type.note, color = look.quiet) },
            second = {
                if (pane.bool("has_split")) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        LegendItem(look.quiet, "Threads", pane.str("threads_label"))
                        LegendItem(look.bar, "Other", pane.str("others_label"))
                    }
                }
            }
        )
        if (!pane.bool("has_data")) {
            Box(Modifier.fillMaxWidth().height(126.dp)) {
                Text("Not measured yet", style = Type.control, color = look.quiet)
            }
            return@Column
        }
        val scale = pane.strings("scale")
        val times = pane.strings("times")
        val steps = pane.getJSONArray("steps")
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(
                Modifier.width(40.dp.grown).height(104.dp),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.SpaceBetween
            ) {
                for (label in scale) Text(label, style = Type.note, color = look.quiet)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Canvas(Modifier.fillMaxWidth().height(104.dp)) {
                    val lineH = 1.dp.toPx()
                    for (y in listOf(0f, size.height / 2f, size.height - lineH)) {
                        drawRect(look.line, Offset(0f, y), DrawSize(size.width, lineH))
                    }
                    val slot = size.width / steps.length()
                    val barW = (slot - 1.dp.toPx()).coerceAtLeast(1f)
                    val gap = 1.dp.toPx()
                    for (i in 0 until steps.length()) {
                        val pair = steps.optJSONArray(i) ?: continue
                        val threadsH = (pair.optDouble(0, 0.0).toFloat() * size.height)
                        val othersH = (pair.optDouble(1, 0.0).toFloat() * size.height)
                        val x = i * slot
                        var bottom = size.height
                        if (threadsH >= 1f) {
                            val h = threadsH.coerceAtMost(bottom)
                            drawRect(look.quiet, Offset(x, bottom - h), DrawSize(barW, h))
                            bottom -= h + gap
                        }
                        if (othersH >= 1f && bottom > 0f) {
                            val h = othersH.coerceAtMost(bottom)
                            drawRect(look.bar, Offset(x, bottom - h), DrawSize(barW, h))
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    for (time in times) {
                        Text(time, style = Type.note, color = look.quiet)
                    }
                    Text("Now", style = Type.note, color = look.quiet)
                }
            }
        }
    }
}

@Composable
private fun LegendItem(colour: Color, name: String, value: String) {
    val look = LocalLook.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        Spacer(Modifier.size(8.dp).background(colour, RoundedCornerShape(2.dp)))
        Text(name, style = Type.note, color = look.text, maxLines = 1)
        if (value.isNotEmpty()) Text(value, style = Type.note, color = look.quiet, maxLines = 1)
    }
}

@Composable
private fun DiskPaneView(pane: JSONObject) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        BesideOrBelow(
            spacing = 6.dp,
            first = { Text(pane.str("title"), style = Type.note, color = look.quiet) },
            second = {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(pane.str("total"), style = Type.sans(Size.note, FontWeight.SemiBold), color = look.text)
                    Text(pane.str("of_used"), style = Type.note, color = look.quiet)
                }
            }
        )
        val parts = pane.rows("parts")
        if (parts.isEmpty()) {
            Box(Modifier.fillMaxWidth().height(126.dp)) {
                Text("Not measured yet", style = Type.control, color = look.quiet)
            }
            return@Column
        }
        val isLarge = LocalDensity.current.fontScale > 1f
        Column(
            Modifier.heightIn(min = 126.dp),
            verticalArrangement = Arrangement.spacedBy(if (isLarge) 10.dp else 6.dp)
        ) {
            for (part in parts) {
                val name = part.str("name")
                val size = part.str("size")
                val share = part.optDouble("share", 0.0).toFloat()
                if (isLarge) {
                    Column(
                        Modifier.fillMaxWidth().clearAndSetSemantics { contentDescription = "$name, $size" },
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        BesideOrBelow(
                            spacing = 10.dp,
                            first = { Text(name, style = Type.note, color = look.text) },
                            second = { Text(size, style = Type.note, color = look.quiet) }
                        )
                        Box(Modifier.fillMaxWidth().height(8.dp)) {
                            Spacer(
                                Modifier
                                    .fillMaxWidth(share.coerceAtLeast(0.02f))
                                    .fillMaxHeight()
                                    .background(look.quiet, RoundedCornerShape(2.dp))
                            )
                        }
                    }
                } else {
                    Row(
                        Modifier.fillMaxWidth().clearAndSetSemantics { contentDescription = "$name, $size" },
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Text(
                            name,
                            Modifier.width(92.dp),
                            style = Type.note,
                            color = look.text,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                        Box(Modifier.weight(1f).height(8.dp)) {
                            Spacer(
                                Modifier
                                    .fillMaxWidth(share.coerceAtLeast(0.02f))
                                    .fillMaxHeight()
                                    .background(look.quiet, RoundedCornerShape(2.dp))
                            )
                        }
                        Text(
                            size,
                            Modifier.width(56.dp),
                            style = Type.note,
                            color = look.quiet,
                            maxLines = 1
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun LoadThreadRow(line: JSONObject, open: () -> Unit) {
    val look = LocalLook.current
    Box(Modifier.press(action = open)) {
        Panel {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        line.str("title"),
                        style = Type.sans(Size.control, FontWeight.Medium),
                        color = look.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        line.str("about"),
                        style = Type.note,
                        color = look.quiet,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                Text(line.str("says"), style = Type.control, color = look.quiet, maxLines = 1)
                Icon("chevron-right", 14.dp, look.quiet)
            }
        }
    }
}
