package tools.meh.phone

import android.animation.ValueAnimator
import android.content.res.AssetManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.os.SystemClock
import android.util.Base64
import android.util.LruCache
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.*
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.DialogWindowProvider
import com.caverock.androidsvg.SVG
import kotlin.math.PI
import kotlin.math.cos
import kotlinx.coroutines.delay
import org.json.JSONObject

val LocalStill = staticCompositionLocalOf { false }

@Composable
internal fun deviceKind() = if (LocalConfiguration.current.smallestScreenWidthDp >= 600) "tablet" else "phone"

object Motion {
    val curve = CubicBezierEasing(0.2f, 0.8f, 0.2f, 1f)
    const val quick = 120
    const val usual = 200
    val ringDiameter = 7.4.dp
    val ringStroke = 1.3.dp
    const val ringRestOpacity = 0.55f
    const val ringRestScale = 0.9f
    const val ringPeakScale = 1.12f
    const val ringTurnMs = 2100L
    const val ringStepMs = 850L
    const val ringMinRoundMs = 4600L
    const val ringPeakAt = 0.42f
    const val ringTickMs = 34L
    const val stillCheckMs = 1000L

    fun ringTurn(elapsedMs: Long, index: Int, count: Int): Pair<Float, Float> {
        if (count <= 0) return ringRestScale to ringRestOpacity
        val round = maxOf(count.toLong() * ringStepMs, ringMinRoundMs)
        val offset = (index.toLong() * ringStepMs) % round
        val phase = ((elapsedMs % round) + round - offset) % round
        if (phase >= ringTurnMs) return ringRestScale to ringRestOpacity
        val frac = phase.toFloat() / ringTurnMs.toFloat()
        val raw = if (frac < ringPeakAt) frac / ringPeakAt else 1f - (frac - ringPeakAt) / (1f - ringPeakAt)
        val eased = (0.5 - 0.5 * cos(PI * raw.coerceIn(0f, 1f))).toFloat()
        val scale = ringRestScale + (ringPeakScale - ringRestScale) * eased
        val alpha = ringRestOpacity + (1f - ringRestOpacity) * eased
        return scale to alpha
    }
}

@OptIn(ExperimentalFoundationApi::class)
fun Modifier.press(
    enabled: Boolean = true,
    role: Role? = Role.Button,
    longPress: (() -> Unit)? = null,
    drag: HoldDrag? = null,
    fades: Boolean = true,
    action: () -> Unit
): Modifier = composed {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val opacity by animateFloatAsState(
        if (pressed && fades) 0.7f else 1f,
        tween(if (LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
    )
    val drawn = graphicsLayer { alpha = opacity }
    if (longPress == null) {
        drawn.clickable(source, null, enabled, role = role, onClick = action)
    } else {
        val state = remember { LongPressState() }
        val current by rememberUpdatedState(drag)
        val dragging = if (drag == null) Modifier else {
            Modifier.onPlaced { state.coordinates = it }.pointerInput(state) { detectDragAfterHold(state) { current } }
        }
        val onLongPress = {
            state.isActive = true
            longPress()
        }
        drawn.then(dragging).combinedClickable(source, null, enabled, role = role, onLongClick = onLongPress, onClick = action)
    }
}

fun Modifier.closesMenu(close: () -> Unit) =
    clickable(null, null, onClick = close).semantics { contentDescription = "Close the menu" }

fun Modifier.blockTapsBehind() = clickable(null, null) {}

fun Modifier.leadsTo(focus: FocusRequester) = focusProperties { onEnter = { focus.requestFocus() } }.focusGroup()

@Composable
fun Modifier.interceptKeys(menu: FocusRequester, back: () -> Unit): Modifier {
    val input = LocalInputModeManager.current
    return onPreInterceptKeyBeforeSoftKeyboard {
        if (it.nativeKeyEvent.isSystem) return@onPreInterceptKeyBeforeSoftKeyboard false
        if (it.type == KeyEventType.KeyDown) when (it.key) {
            Key.Tab -> if (input.requestInputMode(InputMode.Keyboard)) menu.requestFocus()
            Key.Escape -> back()
        }
        true
    }
}

fun Modifier.holdsFocus(focus: FocusRequester, back: () -> Unit) = onKeyEvent {
    val isEscape = it.key == Key.Escape
    if (isEscape && it.type == KeyEventType.KeyDown) back()
    isEscape
}.focusRequester(focus).focusGroup()

@Composable
fun TakesFocus(focus: FocusRequester, page: Any?) {
    LaunchedEffect(page) {
        withFrameNanos {}
        focus.requestFocus()
    }
}

@Composable
fun Modifier.getsFocusBackFrom(isOpen: Boolean): Modifier {
    val focus = remember { FocusRequester() }
    var wasOpen by remember { mutableStateOf(false) }
    LaunchedEffect(isOpen) {
        if (wasOpen && !isOpen) focus.requestFocus()
        wasOpen = isOpen
    }
    return focusRequester(focus).focusGroup()
}

object Drawings {
    var brought by mutableStateOf(emptyMap<String, ImageBitmap>())
        private set

    fun hear(said: JSONObject) {
        val drawings = said.getJSONObject("drawings")
        brought = drawings.keys().asSequence().mapNotNull { name ->
            val png = Base64.decode(drawings.getString(name), Base64.DEFAULT)
            BitmapFactory.decodeByteArray(png, 0, png.size)?.let { name to it.asImageBitmap() }
        }.toMap()
    }
}

object ProjectIcons {
    var brought by mutableStateOf(emptyMap<String, ImageBitmap>())
        private set

    fun hear(said: JSONObject) {
        val next = if (said.optBoolean("replace", false)) {
            mutableMapOf()
        } else {
            brought.toMutableMap()
        }
        said.strings("removed").forEach(next::remove)
        val added = said.optJSONObject("added")
        if (added != null) {
            added.keys().forEach { sum ->
                val png = Base64.decode(added.getString(sum), Base64.DEFAULT)
                BitmapFactory.decodeByteArray(png, 0, png.size)?.let {
                    next[sum] = it.asImageBitmap()
                }
            }
        }
        brought = next
    }

    fun clear() {
        brought = emptyMap()
    }
}

@Composable
fun ProjectIconView(icon: ProjectIcon?, size: Dp = Size.projectTile, onInverted: Boolean = false) {
    val look = LocalLook.current
    val shape = RoundedCornerShape((size.value * 0.25f).coerceIn(3f, 8f).dp)
    Box(Modifier.size(size), contentAlignment = Alignment.Center) {
        if (icon is ProjectIcon.Tile) {
            val image = icon.image
            val bitmap = image?.let { ProjectIcons.brought[it.sum] }
            if (bitmap != null) {
                val isDarkSurface = if (onInverted) !look.isDark else look.isDark
                val fades = if (isDarkSurface) image.fadesOnDark else image.fadesOnLight
                if (fades) {
                    Box(
                        Modifier.fillMaxSize().background(if (onInverted) look.ink else look.text, shape),
                        contentAlignment = Alignment.Center
                    ) {
                        Image(
                            bitmap = bitmap,
                            contentDescription = null,
                            contentScale = ContentScale.Fit,
                            modifier = Modifier.size(size * 0.72f)
                        )
                    }
                } else {
                    Image(
                        bitmap = bitmap,
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize().clip(shape)
                    )
                }
            } else {
                val label = icon.label
                val (bg, fg) = look.projectTint(icon.tint.toInt())
                val fontSize = (size.value * if (label.length == 1) 0.54f else 0.46f)
                    .coerceAtLeast(if (label.length == 1) 7.5f else 6.5f).sp
                Box(
                    Modifier.fillMaxSize().background(bg, shape),
                    contentAlignment = Alignment.Center
                ) {
                    val glyph = icon.glyph
                    if (glyph != null) Icon(glyph, size * 0.72f, fg) else Text(
                        label,
                        color = fg,
                        style = Type.sans(fontSize, FontWeight.SemiBold),
                        maxLines = 1
                    )
                }
            }
        } else {
            Box(
                Modifier.fillMaxSize().background(look.raise2, shape),
                contentAlignment = Alignment.Center
            ) {
                Icon(Icons.chat, size * 0.72f, look.quiet)
            }
        }
    }
}

private val drawings = LruCache<String, ImageBitmap>(128)

private fun AssetManager.icon(name: String, pixels: Int): ImageBitmap? {
    val key = "$name-$pixels"
    drawings[key]?.let { return it }
    if (name.isBlank() || '/' in name) return null
    val svg = runCatching { SVG.getFromAsset(this, "icons/$name.svg") }.getOrNull() ?: return null
    val image = Bitmap.createBitmap(pixels, pixels, Bitmap.Config.ARGB_8888)
    svg.setDocumentWidth("100%")
    svg.setDocumentHeight("100%")
    svg.renderToCanvas(Canvas(image))
    return image.asImageBitmap().also { drawings.put(key, it) }
}

@Composable
fun Icon(
    name: String,
    size: Dp = Size.icon,
    color: Color = LocalLook.current.quiet,
    modifier: Modifier = Modifier
) {
    val assets = LocalContext.current.assets
    val pixels = with(LocalDensity.current) { size.roundToPx() }
    val image = Drawings.brought[name] ?: remember(name, pixels) {
        assets.icon(name, pixels) ?: assets.icon(Icons.unknown, pixels).takeIf { name.isNotBlank() }
    }
    if (image == null) {
        Spacer(modifier.size(size))
    } else {
        Image(
            image, null, modifier.size(size), colorFilter = ColorFilter.tint(color), filterQuality = FilterQuality.Medium
        )
    }
}

@Composable
fun IconButton(
    icon: String,
    name: String,
    isOn: Boolean = false,
    color: Color = LocalLook.current.quiet,
    unreadTone: UnreadTone? = null,
    cutout: Color = LocalLook.current.rail,
    enabled: Boolean = true,
    action: () -> Unit
) {
    val look = LocalLook.current
    val dotCutout = if (isOn) look.pick else cutout
    Box(
        Modifier.size(Size.row).press(enabled = enabled, action = action).semantics {
            contentDescription = name
            if (isOn) selected = true
        },
        contentAlignment = Alignment.Center
    ) {
        if (isOn) Spacer(Modifier.size(30.dp).background(look.pick, RoundedCornerShape(Rounded.control)))
        Box(Modifier.size(Size.iconAlone), contentAlignment = Alignment.Center) {
            Icon(icon, Size.iconAlone, if (!enabled) look.faint else if (isOn) look.text else color)
            if (unreadTone != null) {
                Box(
                    Modifier.align(Alignment.TopEnd)
                        .offset(x = 2.dp, y = (-2).dp)
                        .size(9.dp)
                        .background(dotCutout, CircleShape),
                    contentAlignment = Alignment.Center
                ) {
                    Box(Modifier.size(6.dp).background(look.pageUnread(unreadTone), CircleShape))
                }
            }
        }
    }
}

@Composable
private fun ringClock(active: Boolean): State<Long?> {
    fun now() = if (ValueAnimator.areAnimatorsEnabled()) SystemClock.uptimeMillis() else null
    return produceState(if (active) now() else null, active) {
        while (active) {
            withFrameNanos { value = now() }
            val waits = if (value == null) Motion.stillCheckMs else Motion.ringTickMs
            delay(waits - SystemClock.uptimeMillis() % waits)
        }
        value = null
    }
}

@Composable
internal fun spinAngle(turns: Boolean, roundMs: Long): () -> Float {
    val clock = ringClock(turns && !LocalStill.current)
    return { ((clock.value ?: 0L) % roundMs) * 360f / roundMs }
}

@Composable
fun StateMark(
    state: RowState?,
    working: Boolean = false,
    turnIndex: Int = 0,
    turnCount: Int = 1,
    boxSize: Dp = Size.icon
) {
    val look = LocalLook.current
    val clock = ringClock(state == RowState.Working && working && !LocalStill.current)
    Box(Modifier.size(boxSize), contentAlignment = Alignment.Center) {
        when (state) {
            RowState.NeedsYou -> Dot(look.needsYou)
            RowState.Failed -> Dot(look.failed)
            RowState.Unread -> Dot(look.news)
            RowState.Working -> {
                Spacer(
                    Modifier
                        .size(10.dp)
                        .graphicsLayer {
                            val (scale, alpha) = clock.value?.let { Motion.ringTurn(it, turnIndex, turnCount) }
                                ?: (Motion.ringRestScale to Motion.ringRestOpacity)
                            scaleX = scale
                            scaleY = scale
                            this.alpha = alpha
                        }
                        .drawBehind {
                            drawCircle(
                                color = look.ring,
                                radius = Motion.ringDiameter.toPx() / 2f,
                                style = Stroke(Motion.ringStroke.toPx())
                            )
                        }
                )
            }
            RowState.Later -> {
                Spacer(
                    Modifier
                        .size(10.dp)
                        .graphicsLayer { alpha = 0.7f }
                        .drawBehind {
                            drawCircle(
                                color = look.ring,
                                radius = Motion.ringDiameter.toPx() / 2f,
                                style = Stroke(
                                    width = Motion.ringStroke.toPx(),
                                    pathEffect = PathEffect.dashPathEffect(
                                        floatArrayOf(1.9.dp.toPx(), 1.98.dp.toPx())
                                    )
                                )
                            )
                        }
                )
            }
            RowState.Quiet, null -> {}
        }
    }
}

@Composable
internal fun Dot(color: Color, modifier: Modifier = Modifier) {
    Spacer(modifier.size(8.dp).background(color, CircleShape))
}

@Composable
fun CornerSpinner(working: Boolean, size: Dp = 9.5.dp) {
    val look = LocalLook.current
    val clock = ringClock(working && !LocalStill.current)
    Spacer(
        Modifier
            .size(size)
            .drawBehind {
                val strokePx = 1.75.dp.toPx()
                val inset = strokePx / 2f
                val arcSize = androidx.compose.ui.geometry.Size(this.size.width - strokePx, this.size.height - strokePx)
                val topLeft = androidx.compose.ui.geometry.Offset(inset, inset)
                val radius = (this.size.minDimension - strokePx) / 2f
                val elapsed = clock.value
                if (elapsed != null) {
                    val startAngle = ((elapsed % 1050L) / 1050f) * 360f - 90f
                    drawCircle(
                        color = look.text.copy(alpha = 0.24f),
                        radius = radius,
                        style = Stroke(strokePx)
                    )
                    drawArc(
                        color = look.text,
                        startAngle = startAngle,
                        sweepAngle = 105f,
                        useCenter = false,
                        topLeft = topLeft,
                        size = arcSize,
                        style = Stroke(strokePx, cap = StrokeCap.Round)
                    )
                } else {
                    drawCircle(
                        color = look.text.copy(alpha = 0.65f),
                        radius = radius,
                        style = Stroke(strokePx)
                    )
                }
            }
    )
}

@Composable
fun BesideOrBelow(
    spacing: Dp = 10.dp,
    verticalSpacing: Dp = 6.dp,
    first: @Composable () -> Unit,
    second: @Composable () -> Unit
) {
    Layout(content = {
        Box { first() }
        Box { second() }
    }) { measurables, constraints ->
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val firstPlace = measurables[0].measure(loose)
        val secondPlace = measurables[1].measure(loose)
        val gap = spacing.roundToPx()
        val maxW = constraints.maxWidth
        val firstEmpty = firstPlace.width == 0 && firstPlace.height == 0
        val secondEmpty = secondPlace.width == 0 && secondPlace.height == 0
        if (firstEmpty || secondEmpty || maxW == Constraints.Infinity || firstPlace.width + gap + secondPlace.width <= maxW) {
            val width = if (maxW == Constraints.Infinity) {
                if (firstEmpty || secondEmpty) firstPlace.width + secondPlace.width else firstPlace.width + gap + secondPlace.width
            } else maxW
            val height = maxOf(firstPlace.height, secondPlace.height, constraints.minHeight)
            layout(width, height) {
                if (!firstEmpty) firstPlace.place(0, (height - firstPlace.height) / 2)
                if (!secondEmpty) secondPlace.place(width - secondPlace.width, (height - secondPlace.height) / 2)
            }
        } else {
            val verticalGap = verticalSpacing.roundToPx()
            val height = maxOf(firstPlace.height + verticalGap + secondPlace.height, constraints.minHeight)
            layout(maxW, height) {
                firstPlace.place(0, 0)
                secondPlace.place(0, firstPlace.height + verticalGap)
            }
        }
    }
}

@Composable
fun FailedLine(words: String) = IconLine("x", LocalLook.current.failed, words)

@Composable
fun WarningLine(words: String) = IconLine(Icons.warning, LocalLook.current.needsYou, words)

@Composable
private fun IconLine(icon: String, color: Color, words: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(icon, color = color, modifier = Modifier.padding(top = 1.dp))
        Text(words, style = Type.control, color = LocalLook.current.text)
    }
}

@Composable
private fun Round(
    name: String,
    isWithin: Boolean,
    isMain: Boolean,
    isOff: Boolean,
    action: () -> Unit,
    symbol: @Composable (Color) -> Unit
) {
    val look = LocalLook.current
    val talkSize = LocalTalkSize.current
    val touched = if (isWithin) Size.row else talkSize.height
    val drawn = if (isWithin) talkSize.within else talkSize.height
    val ground = if (!isMain) look.pop else if (isOff) look.button else look.main
    Box(
        Modifier.size(touched).clip(CircleShape).press(!isOff, action = action).padding((touched - drawn) / 2)
            .background(ground, CircleShape).then(if (isMain) Modifier else Modifier.outlined(CircleShape))
            .semantics { contentDescription = name },
        contentAlignment = Alignment.Center
    ) {
        symbol(if (isOff) look.faint else if (isMain) look.ink else look.text)
    }
}

@Composable
fun RoundButton(icon: String, name: String, isMain: Boolean = false, action: () -> Unit) {
    Round(name, false, isMain, false, action) { Icon(icon, Size.iconAlone, it) }
}

@Composable
fun SendButton(isOff: Boolean, isWithin: Boolean = false, action: () -> Unit) {
    Round("Send", isWithin, true, isOff, action) { Icon("arrow-up", Size.iconAlone, it) }
}

@Composable
fun StopButton(isOff: Boolean, isWithin: Boolean = false, action: () -> Unit) {
    Round("Stop", isWithin, isWithin, isOff, action) {
        Spacer(Modifier.size(14.dp).background(it, RoundedCornerShape(2.dp)))
    }
}

@Composable
fun Modifier.outlined(outline: Shape) = border(1.dp, LocalLook.current.line, outline)

@Composable
fun Modifier.typingGround(): Modifier {
    val outline = RoundedCornerShape(Rounded.control)
    return background(LocalLook.current.pop, outline).outlined(outline)
}

@Composable
fun Modifier.outlinedGroup(): Modifier {
    val outline = RoundedCornerShape(Rounded.popup)
    return clip(outline).background(LocalLook.current.line).outlined(outline)
}

@Composable
fun Modifier.listedRow(isFirst: Boolean, isLast: Boolean): Modifier {
    fun shape(corner: Dp): Shape {
        val top = if (isFirst) corner else 0.dp
        val bottom = if (isLast) corner else 0.dp
        return RoundedCornerShape(top, top, bottom, bottom)
    }
    return background(LocalLook.current.line, shape(Rounded.popup))
        .padding(start = 1.dp, top = 1.dp, end = 1.dp, bottom = if (isLast) 1.dp else 0.dp)
        .clip(shape(Rounded.popup - 1.dp))
        .background(LocalLook.current.ink)
}

@Composable
internal fun SettingsGroup(rows: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.outlinedGroup(),
        verticalArrangement = Arrangement.spacedBy(1.dp),
        content = rows
    )
}

@Composable
fun RowGroup(title: String, rows: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(title, Modifier.semantics { heading() }, style = Type.heading, color = LocalLook.current.text)
        SettingsGroup(rows)
    }
}

@Composable
fun Panel(isChosen: Boolean = false, isSlim: Boolean = false, content: @Composable BoxScope.() -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.fillMaxWidth().heightIn(min = if (isSlim) Size.row else 60.dp)
            .background(if (isChosen) look.raise2 else look.ink)
            .padding(horizontal = 16.dp, vertical = if (isSlim) 0.dp else 10.dp),
        contentAlignment = Alignment.CenterStart,
        content = content
    )
}

@Composable
fun Ring(percent: Int, color: Color, modifier: Modifier, track: Color = Color.Transparent) {
    val sweep by animateFloatAsState(
        3.6f * percent,
        tween(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    )
    Spacer(modifier.drawBehind {
        val ring = Stroke(2.dp.toPx(), cap = StrokeCap.Round)
        drawCircle(track, style = ring)
        drawArc(color, -90f, sweep, false, style = ring)
    })
}

@Composable
fun <T> IconSegments(choices: List<Triple<T, String, String>>, chosen: T, choose: (T) -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.background(if (look.isDark) look.deep else look.raise2, RoundedCornerShape(Rounded.card)).padding(2.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp)
    ) {
        for ((value, icon, name) in choices) {
            val isOn = chosen == value
            val ground = if (!isOn) Color.Transparent else if (look.isDark) look.raise3 else look.ink
            Box(
                Modifier.size(Size.row, 40.dp).press { choose(value) }.semantics {
                    contentDescription = name
                    selected = isOn
                }.background(ground, RoundedCornerShape(Rounded.control)),
                contentAlignment = Alignment.Center
            ) {
                Icon(icon, Size.iconAlone, if (isOn) look.text else look.quiet)
            }
        }
    }
}

@Composable
fun WordSegments(choices: List<String>, chosen: String, modifier: Modifier = Modifier, choose: (String) -> Unit) {
    val look = LocalLook.current
    Row(
        modifier.fillMaxWidth()
            .background(if (look.isDark) look.deep else look.raise2, RoundedCornerShape(Rounded.card)).padding(2.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp)
    ) {
        for (words in choices) {
            val isOn = chosen == words
            val ground = if (!isOn) Color.Transparent else if (look.isDark) look.raise3 else look.ink
            Box(
                Modifier.weight(1f).height(40.dp).press { choose(words) }.semantics { selected = isOn }
                    .background(ground, RoundedCornerShape(Rounded.control)),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    words, style = if (isOn) Type.sans(Size.control, FontWeight.SemiBold) else Type.control,
                    color = if (isOn) look.text else look.quiet
                )
            }
        }
    }
}

@Composable
fun Switch(isOn: Boolean) {
    val look = LocalLook.current
    val position by animateDpAsState(
        if (isOn) 18.dp else 0.dp,
        tween(if (LocalStill.current) 0 else Motion.usual, easing = Motion.curve)
    )
    Box(Modifier.width(Size.row).background(if (isOn) look.main else look.raise3, CircleShape).padding(3.dp)) {
        Spacer(Modifier.offset(x = position).size(20.dp).background(if (isOn) look.ink else look.quiet, CircleShape))
    }
}

@Composable
fun Within(title: String) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon("corner-left-up", 12.dp, look.faint)
        Text(title, style = Type.label, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
fun PullRequestIcon(name: String, tone: Tone, size: Dp = 12.dp) {
    Icon(name, size, LocalLook.current.colour(tone))
}

@Composable
fun Tick(ticked: String) {
    val look = LocalLook.current
    val isOn = ticked != "none"
    Box(
        Modifier.size(20.dp).background(if (isOn) look.main else look.raise3, RoundedCornerShape(Rounded.small)),
        Alignment.Center
    ) {
        if (ticked == "all") Icon("check", 14.dp, look.ink)
        if (ticked == "some") Spacer(Modifier.size(10.dp, 2.dp).background(look.ink))
    }
}

@Composable
fun PlainButton(words: String, says: String? = null, isOn: Boolean = true, action: () -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.heightIn(min = Size.row)
            .background(look.button, RoundedCornerShape(Rounded.control))
            .press(isOn, action = action).semantics { if (says != null) contentDescription = says }
            .padding(horizontal = 14.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(words, style = Type.control, color = if (isOn) look.text else look.faint)
    }
}

@Composable
fun SubmitButton(words: String, enabled: Boolean = true, modifier: Modifier = Modifier.fillMaxWidth(), action: () -> Unit) {
    val look = LocalLook.current
    Box(
        modifier.heightIn(min = Size.row).press(enabled, action = action)
            .background(if (enabled) look.main else look.button, RoundedCornerShape(Rounded.control)),
        contentAlignment = Alignment.Center
    ) {
        Text(words, style = Type.sans(Size.control, FontWeight.SemiBold), color = if (enabled) look.ink else look.faint)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Sheet(
    dismiss: () -> Unit,
    large: Boolean = false,
    handle: Boolean = true,
    hasPages: Boolean = false,
    fits: Boolean = false,
    back: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit
) {
    val look = LocalLook.current
    val onCover = LocalOnCoverToasts.current
    if (!hasPages && onCover != null) {
        DisposableEffect(onCover) {
            onCover(true)
            onDispose { onCover(false) }
        }
    }
    ModalBottomSheet(
        onDismissRequest = dismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = large || fits),
        shape = RoundedCornerShape(topStart = Rounded.popup, topEnd = Rounded.popup),
        containerColor = if (large) look.ink else look.pop,
        contentColor = look.text,
        scrimColor = look.deep.copy(alpha = if (look.isDark) 0.6f else 0.4f),
        tonalElevation = 0.dp,
        properties = ModalBottomSheetProperties(shouldDismissOnBackPress = !hasPages && back == null),
        dragHandle = if (!handle) null else ({
            Spacer(Modifier.padding(vertical = 10.dp).size(36.dp, 4.dp).background(look.bar, CircleShape))
        })
    ) {
        val window = (LocalView.current.parent as? DialogWindowProvider)?.window
        SideEffect { window?.bars(look) }
        BackHandler(back != null) { back?.invoke() }
        content()
    }
}
