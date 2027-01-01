package tools.meh.phone

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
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

@Composable
internal fun DeviceLoadSection(load: DeviceLoad, openThread: (String) -> Unit) {
    val look = LocalLook.current
    if (load.meters.isEmpty()) return
    var chosen by remember(load.device) { mutableStateOf<LoadKind?>(null) }
    val selectedKind = chosen ?: load.opensOn
    val report = load.report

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
                if (load.beside != null) {
                    Text(load.beside, style = Type.control, color = look.quiet, maxLines = 1)
                }
            }
            Column(
                Modifier
                    .fillMaxWidth()
                    .outlined(RoundedCornerShape(Rounded.popup))
                    .padding(6.dp)
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    for (meter in load.meters) {
                        MeterSegment(
                            meter = meter,
                            isOld = load.isOld,
                            isSelected = report != null && selectedKind == meter.kind,
                            isInteractive = report != null,
                            modifier = Modifier.weight(1f)
                        ) { chosen = meter.kind }
                    }
                }
                if (report != null) {
                    Box(Modifier.padding(start = 10.dp, end = 10.dp, top = 14.dp, bottom = 8.dp)) {
                        when (selectedKind) {
                            LoadKind.Cpu -> DayPaneView(report.cpu)
                            LoadKind.Memory -> DayPaneView(report.memory)
                            LoadKind.Disk -> DiskPaneView(report.disk)
                        }
                    }
                } else if (load.whyNone != null) {
                    Text(
                        load.whyNone,
                        Modifier.padding(start = 10.dp, end = 10.dp, top = 14.dp, bottom = 8.dp),
                        style = Type.control,
                        color = look.quiet
                    )
                }
            }
        }
        if (report?.hasThreads == true) {
            val threads = when (selectedKind) {
                LoadKind.Cpu -> report.cpu.threads
                LoadKind.Memory -> report.memory.threads
                LoadKind.Disk -> report.disk.threads
            }
            RowGroup(threads.heading) {
                if (threads.lines.isEmpty()) {
                    Panel { Text(threads.none, style = Type.control, color = look.quiet) }
                } else {
                    for (line in threads.lines) {
                        LoadThreadRow(line) { openThread(line.thread) }
                    }
                }
            }
        }
    }
}

@Composable
internal fun DeviceCleanedSection(cleaned: CleanedUp, openThread: (String) -> Unit) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom) {
            Text(
                "Cleaned up",
                Modifier.semantics { heading() },
                style = Type.heading,
                color = look.text
            )
            Spacer(Modifier.weight(1f))
            Text(cleaned.freed, style = Type.control, color = look.quiet, maxLines = 1)
        }
        SettingsGroup {
            for (line in cleaned.threads) {
                LoadThreadRow(line) { openThread(line.thread) }
            }
        }
    }
}

@Composable
private fun MeterSegment(
    meter: LoadMeter,
    isOld: Boolean,
    isSelected: Boolean,
    isInteractive: Boolean,
    modifier: Modifier,
    onSelect: () -> Unit
) {
    val look = LocalLook.current
    val ground = if (isSelected) look.pick else Color.Transparent
    val fill = if (meter.isShort) look.text else look.quiet
    val percent = meter.percent.coerceIn(0, 100) / 100f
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
                meter.name,
                style = Type.note,
                color = if (isSelected) look.text else look.quiet,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            if (meter.needsYou) StateMark(RowState.NeedsYou)
        }
        val value = meter.value.ifEmpty { "—" }
        Text(
            value,
            style = Type.sans(Size.control, FontWeight.SemiBold),
            color = if (isOld) look.quiet else look.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        HatchMeter(
            if (animated > 0f) animated.coerceAtLeast(0.04f) else 0f,
            fill, Modifier.height(5.dp).alpha(if (isOld) 0.6f else 1f)
        )
        Text(
            meter.note.ifEmpty { " " },
            style = Type.note,
            color = look.quiet,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun DayPaneView(pane: LoadDay) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        BesideOrBelow(
            spacing = 8.dp,
            first = { Text(pane.title, style = Type.note, color = look.quiet) },
            second = {
                if (pane.split != null) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        LegendItem(look.quiet, "Threads", pane.split.threads)
                        LegendItem(look.ring, "Other", pane.split.others)
                    }
                }
            }
        )
        if (!pane.hasData) {
            Box(Modifier.fillMaxWidth().height(126.dp)) {
                Text("Not measured yet", style = Type.control, color = look.quiet)
            }
            return@Column
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(
                Modifier.width(40.dp.grown).height(104.dp),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.SpaceBetween
            ) {
                for (label in listOf(pane.scale.top, pane.scale.middle, pane.scale.bottom)) Text(label, style = Type.note, color = look.quiet)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Canvas(Modifier.fillMaxWidth().height(104.dp)) {
                    val lineH = 1.dp.toPx()
                    for (y in listOf(0f, size.height / 2f, size.height - lineH)) {
                        drawRect(look.line, Offset(0f, y), DrawSize(size.width, lineH))
                    }
                    val slot = size.width / pane.steps.size
                    val barW = (slot - 1.dp.toPx()).coerceAtLeast(1f)
                    val gap = 1.dp.toPx()
                    for ((i, step) in pane.steps.withIndex()) {
                        if (step == null) continue
                        val threadsH = step.threads.toFloat() * size.height
                        val othersH = step.others.toFloat() * size.height
                        val x = i * slot
                        var bottom = size.height
                        if (threadsH >= 1f) {
                            val h = threadsH.coerceAtMost(bottom)
                            hatchBar(Rect(x, bottom - h, x + barW, bottom), look.quiet, vertical = true)
                            bottom -= h + gap
                        }
                        if (othersH >= 1f && bottom > 0f) {
                            val h = othersH.coerceAtMost(bottom)
                            hatchBar(Rect(x, bottom - h, x + barW, bottom), look.ring, vertical = true)
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    for (time in pane.times) {
                        Text(time, style = Type.note, color = look.quiet)
                    }
                    Text("Now", style = Type.note, color = look.quiet)
                }
            }
        }
    }
}

@Composable
private fun LegendItem(colour: Color, name: String, value: String?) {
    val look = LocalLook.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        Spacer(Modifier.size(8.dp).background(colour, RoundedCornerShape(2.dp)))
        Text(name, style = Type.note, color = look.text, maxLines = 1)
        if (value != null) Text(value, style = Type.note, color = look.quiet, maxLines = 1)
    }
}

@Composable
private fun DiskPaneView(pane: LoadDisk) {
    val look = LocalLook.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        BesideOrBelow(
            spacing = 6.dp,
            first = { Text(pane.title, style = Type.note, color = look.quiet) },
            second = {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(pane.total, style = Type.sans(Size.note, FontWeight.SemiBold), color = look.text)
                    Text(pane.ofUsed, style = Type.note, color = look.quiet)
                }
            }
        )
        if (pane.parts.isEmpty()) {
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
            for (part in pane.parts) {
                val name = part.name
                val size = part.size
                val share = part.share.toFloat()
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
                                    .hatchBar(look.quiet)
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
                                    .hatchBar(look.quiet)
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
private fun LoadThreadRow(line: LoadThread, open: () -> Unit) {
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
                        line.title,
                        style = Type.sans(Size.control, FontWeight.Medium),
                        color = look.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        line.about,
                        style = Type.note,
                        color = look.quiet,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                Text(line.says, style = Type.control, color = look.quiet, maxLines = 1)
                Icon("chevron-right", 14.dp, look.quiet)
            }
        }
    }
}
