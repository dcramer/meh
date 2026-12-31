package tools.meh.phone

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size as Area
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import org.json.JSONObject

data class ToastItem(
    val id: Long,
    val kind: String,
    val icon: String,
    val what: String,
    val more: String?,
    val action: String?
) {
    val spoken: String
        get() = if (!more.isNullOrEmpty()) "$what. $more" else what

    companion object {
        fun from(json: JSONObject) = ToastItem(
            id = json.getLong("id"),
            kind = json.str("kind"),
            icon = json.str("icon"),
            what = json.str("what"),
            more = if (json.isNull("more")) null else json.str("more").ifEmpty { null },
            action = if (json.isNull("action")) null else json.str("action").ifEmpty { null }
        )
    }
}

@Composable
fun ThreadBar(column: ReadingColumn, action: (() -> Unit)? = null, content: @Composable RowScope.() -> Unit) {
    val look = LocalLook.current
    val button = if (action != null) Modifier.press(action = action) else Modifier
    Row(
        Modifier.fillMaxWidth().padding(horizontal = column.besideGround).padding(top = 6.dp)
            .background(look.raise, RoundedCornerShape(Rounded.card))
            .then(button).heightIn(min = Size.row)
            .padding(horizontal = column.bleed, vertical = if (action == null) column.bleed else 0.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = if (action == null) Alignment.Top else Alignment.CenterVertically,
        content = content
    )
}

@Composable
private fun Modifier.blockTapsBehind(): Modifier {
    val source = remember { MutableInteractionSource() }
    return clickable(interactionSource = source, indication = null) {}
}

@Composable
fun ToastOverlay(
    gateway: Gateway,
    alignment: Alignment,
    topInset: Dp,
    horizontalPadding: Dp = 16.dp,
    maxHeight: Dp? = null,
    modifier: Modifier = Modifier
) {
    val savings = gateway.savings
    val toasts = gateway.toasts
    var expandedDownloads by remember { mutableStateOf(false) }
    LaunchedEffect(savings.size) {
        if (savings.size <= 1) expandedDownloads = false
    }
    if (savings.isEmpty() && toasts.isEmpty()) return
    val isTight = (maxHeight != null && maxHeight < 220.dp) || toasts.size >= 2 || LocalDensity.current.fontScale >= 1.3f
    val collapsesDownloads = savings.size > 1 && isTight && !expandedDownloads
    val visibleToasts = if (maxHeight != null && maxHeight < 160.dp && toasts.isNotEmpty()) listOf(toasts.last()) else toasts
    val horizontalAlignment = if (alignment == Alignment.TopEnd) Alignment.End else Alignment.CenterHorizontally

    Box(
        modifier.fillMaxSize().padding(top = topInset, start = horizontalPadding, end = horizontalPadding),
        contentAlignment = alignment
    ) {
        val heightLimit = if (maxHeight != null) Modifier.heightIn(max = maxHeight) else Modifier
        Column(
            Modifier.widthIn(max = 360.dp).fillMaxWidth().then(heightLimit),
            horizontalAlignment = horizontalAlignment,
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            if (collapsesDownloads) {
                SavingSummaryCard(savings) { expandedDownloads = true }
            } else {
                savings.forEach { saving ->
                    key(saving.getLong("id")) {
                        SavingCard(saving) { gateway.ask("stop_saving", "saving" to saving.getLong("id")) }
                    }
                }
            }
            visibleToasts.forEach { toast ->
                key(toast.id) {
                    val isNew = remember(toast.id) { gateway.announcedToasts.add(toast.id) }
                    ToastCard(
                        toast = toast,
                        announce = isNew,
                        dismiss = { gateway.closeToast(toast.id) },
                        runAction = { gateway.runToastAction(toast.id) }
                    )
                }
            }
        }
    }
}

@Composable
private fun SavingCard(saving: JSONObject, stop: () -> Unit) {
    val look = LocalLook.current
    val name = saving.str("name")
    val part = saving.optDouble("part", 0.0).toFloat().coerceIn(0f, 1f)
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row)
            .clip(RoundedCornerShape(Rounded.card)).background(look.text)
            .blockTapsBehind()
            .drawWithContent {
                drawContent()
                val high = 3.dp.toPx()
                drawRect(look.toastRaise, Offset(0f, size.height - high), Area(size.width, high))
                drawRect(look.toastQuiet, Offset(0f, size.height - high), Area(size.width * part, high))
            }
            .padding(start = 12.dp, end = 2.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon("download", color = look.toastQuiet)
        Text(
            name, Modifier.weight(1f), style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink,
            maxLines = 1, overflow = TextOverflow.MiddleEllipsis
        )
        Text(
            saving.str("words"), style = Type.note.copy(fontFeatureSettings = "tnum"),
            color = look.toastQuiet, maxLines = 1
        )
        IconButton("x", "Stop saving $name", color = look.toastQuiet, action = stop)
    }
}

@Composable
private fun SavingSummaryCard(savings: List<JSONObject>, expand: () -> Unit) {
    val look = LocalLook.current
    val part = if (savings.isEmpty()) 0f else {
        savings.sumOf { it.optDouble("part", 0.0).coerceIn(0.0, 1.0) }.toFloat() / savings.size
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = Size.row)
            .clip(RoundedCornerShape(Rounded.card)).background(look.text)
            .press(action = expand)
            .drawWithContent {
                drawContent()
                val high = 3.dp.toPx()
                drawRect(look.toastRaise, Offset(0f, size.height - high), Area(size.width, high))
                drawRect(look.toastQuiet, Offset(0f, size.height - high), Area(size.width * part, high))
            }
            .padding(horizontal = 12.dp)
            .semantics { contentDescription = "Saving ${savings.size} files, show each" },
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon("download", color = look.toastQuiet)
        Text(
            "Saving ${savings.size} files", Modifier.weight(1f),
            style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink, maxLines = 1
        )
        Icon("chevron-down", Size.icon, look.toastQuiet)
    }
}

@Composable
private fun ToastCard(
    toast: ToastItem,
    announce: Boolean,
    dismiss: () -> Unit,
    runAction: () -> Unit
) {
    val look = LocalLook.current
    val still = LocalStill.current
    val density = LocalDensity.current
    val dismissThreshold = with(density) { 24.dp.toPx() }
    val enterShift = with(density) { 8.dp.toPx() }
    val progress = remember(toast.id) { Animatable(if (still || !announce) 1f else 0f) }
    LaunchedEffect(toast.id) {
        if (progress.value < 1f) {
            progress.animateTo(1f, tween(Motion.usual, easing = Motion.curve))
        }
    }
    var lift by remember { mutableFloatStateOf(0f) }
    val markColor = when (toast.kind) {
        "failed" -> look.toastFailed
        "cant" -> look.toastQuiet
        else -> look.ink
    }
    Row(
        Modifier.fillMaxWidth()
            .graphicsLayer {
                alpha = progress.value
                translationY = -enterShift * (1f - progress.value)
            }
            .offset { IntOffset(0, lift.roundToInt()) }
            .clip(RoundedCornerShape(Rounded.card))
            .background(look.text)
            .blockTapsBehind()
            .draggable(
                state = rememberDraggableState { delta -> lift = (lift + delta).coerceAtMost(0f) },
                orientation = Orientation.Vertical,
                onDragStopped = { velocity ->
                    if (lift < -dismissThreshold || velocity < -600f) dismiss() else lift = 0f
                }
            )
            .padding(start = 12.dp, end = if (toast.kind == "failed") 2.dp else 12.dp, top = 11.dp, bottom = 11.dp)
            .semantics(mergeDescendants = false) {
                contentDescription = toast.spoken
                if (announce) {
                    liveRegion = if (toast.kind == "failed") LiveRegionMode.Assertive else LiveRegionMode.Polite
                }
                customActions = listOf(CustomAccessibilityAction("Close") { dismiss(); true })
            },
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.Top
    ) {
        Box(
            Modifier.padding(top = 1.dp).size(18.dp).background(markColor, CircleShape),
            contentAlignment = Alignment.Center
        ) {
            Icon(toast.icon, 12.dp, look.text)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(toast.what, style = Type.sans(Size.control, FontWeight.SemiBold), color = look.ink)
            toast.more?.let { more ->
                Text(more, style = Type.control, color = look.toastQuiet)
            }
        }
        toast.action?.let { actionLabel ->
            Box(
                Modifier
                    .clip(RoundedCornerShape(Rounded.control))
                    .background(look.toastRaise)
                    .press(action = runAction)
                    .padding(horizontal = 8.dp, vertical = 4.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    actionLabel,
                    style = Type.sans(Size.control, FontWeight.SemiBold),
                    color = look.ink
                )
            }
        }
        if (toast.kind == "failed") {
            Box(Modifier.offset(y = (-11).dp)) {
                IconButton("x", "Close", color = look.toastQuiet, action = dismiss)
            }
        }
    }
}
