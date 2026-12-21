package tools.meh.phone

import android.animation.ValueAnimator
import android.content.res.AssetManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.util.LruCache
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogWindowProvider
import com.caverock.androidsvg.SVG
import kotlin.math.PI
import kotlin.math.cos
import org.json.JSONObject

val LocalStill = staticCompositionLocalOf { false }

object Motion {
    val curve = CubicBezierEasing(0.2f, 0.8f, 0.2f, 1f)
    const val quick = 120
    const val usual = 200
    const val slow = 480
}

fun Modifier.press(enabled: Boolean = true, action: () -> Unit): Modifier = composed {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val opacity by animateFloatAsState(
        if (pressed) 0.7f else 1f,
        tween(if (LocalStill.current) 0 else Motion.quick, easing = Motion.curve)
    )
    graphicsLayer { alpha = opacity }.clickable(
        interactionSource = source,
        indication = null,
        role = Role.Button,
        enabled = enabled,
        onClick = action
    )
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
    val image = remember(name, pixels) { assets.icon(name, pixels) }
    if (image == null) {
        Spacer(modifier.size(size))
    } else {
        Image(image, null, modifier.size(size), colorFilter = ColorFilter.tint(color))
    }
}

@Composable
fun IconButton(icon: String, name: String, isOn: Boolean = false, action: () -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.size(Size.row).press(action = action).semantics {
            contentDescription = name
            if (isOn) selected = true
        },
        contentAlignment = Alignment.Center
    ) {
        if (isOn) Spacer(Modifier.size(30.dp).background(look.pick, RoundedCornerShape(Rounded.control)))
        Icon(icon, color = if (isOn) look.text else look.quiet)
    }
}

@Composable
private fun flash(): State<Float> {
    val still = LocalStill.current
    return produceState(0.5f, still) {
        while (!still) {
            val frame = withFrameNanos { it * 30 / 1_000_000_000 }
            value = (frame % 72) / 72f
        }
    }
}

@Composable
fun WorkingWords(
    words: String,
    isWorking: Boolean,
    color: Color,
    style: TextStyle = Type.threadTitle,
    modifier: Modifier = Modifier
) {
    val look = LocalLook.current
    val lit = if (isWorking && ValueAnimator.areAnimatorsEnabled()) {
        val part by flash()
        val colours = listOf(look.faint, look.text, look.faint)
        Modifier.graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
            .drawWithContent {
                drawContent()
                val centre = (part * 1.7f - 0.35f) * size.width
                val wide = size.width * 0.35f
                val light = Brush.horizontalGradient(colours, centre - wide, centre + wide)
                drawRect(light, blendMode = BlendMode.SrcIn)
            }
    } else Modifier
    Text(words, modifier.then(lit), style = style, color = color, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

@Composable
fun StateMark(state: String, working: Boolean = false) {
    val look = LocalLook.current
    val light = if (working && !LocalStill.current && ValueAnimator.areAnimatorsEnabled()) {
        val part by flash()
        Modifier.graphicsLayer { alpha = 0.65f + 0.35f * cos(part * 2 * PI).toFloat() }
    } else Modifier
    Box(Modifier.size(Size.icon).then(light), contentAlignment = Alignment.Center) {
        when (state) {
            "needs_you" -> Dot(look.needsYou)
            "failed" -> Dot(look.failed)
            "unread" -> Dot(look.news)
            "working" -> Icon("ring", 11.dp, look.ring)
            "later" -> Icon("ring-later", 11.dp, look.ring)
        }
    }
}

@Composable
private fun Dot(color: Color) {
    Spacer(Modifier.size(8.dp).background(color, CircleShape))
}

@Composable
fun FailedLine(words: String) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon("x", color = look.failed, modifier = Modifier.padding(top = 1.dp))
        Text(words, style = Type.control, color = look.text)
    }
}

@Composable
private fun Round(
    name: String,
    size: Dp,
    isMain: Boolean,
    isOff: Boolean,
    action: () -> Unit,
    symbol: @Composable (Color) -> Unit
) {
    val look = LocalLook.current
    val ground = if (!isMain) look.raise else if (isOff) look.raise3 else look.text
    Box(
        Modifier.size(size).clip(CircleShape).press(!isOff, action).background(ground)
            .semantics { contentDescription = name },
        contentAlignment = Alignment.Center
    ) {
        symbol(if (isOff) look.faint else if (isMain) look.ink else look.text)
    }
}

@Composable
fun RoundButton(icon: String, name: String, isMain: Boolean = false, action: () -> Unit) {
    Round(name, Size.talk, isMain, false, action) { Icon(icon, 21.dp, it) }
}

@Composable
fun SendButton(isOff: Boolean, size: Dp = Size.talk, action: () -> Unit) {
    Round("Send", size, true, isOff, action) { Icon("arrow-up", 20.dp, it) }
}

@Composable
fun StopButton(hasQueue: Boolean, isOff: Boolean, size: Dp = Size.talk, isMain: Boolean = false, action: () -> Unit) {
    val name = if (hasQueue) "Stop and send what's waiting" else "Stop"
    Round(name, size, isMain, isOff, action) {
        Spacer(Modifier.size(13.dp).background(it, RoundedCornerShape(2.dp)))
    }
}

@Composable
fun RowGroup(title: String, rows: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(title, Modifier.semantics { heading() }, style = Type.heading, color = LocalLook.current.text)
        Column(
            Modifier.clip(RoundedCornerShape(Rounded.popup)),
            verticalArrangement = Arrangement.spacedBy(2.dp),
            content = rows
        )
    }
}

@Composable
fun Panel(isChosen: Boolean = false, content: @Composable BoxScope.() -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.fillMaxWidth().heightIn(min = 60.dp).background(if (isChosen) look.raise2 else look.panel)
            .padding(horizontal = 16.dp, vertical = 10.dp),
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
fun <T> Segments(choices: List<Pair<T, String>>, chosen: T, hasGround: Boolean = true, choose: (T) -> Unit) {
    val look = LocalLook.current
    val ground = if (!hasGround) Color.Transparent else if (look.isDark) look.deep else look.raise2
    val picked = if (!hasGround) look.raise2 else if (look.isDark) look.raise3 else look.ink
    val bold = Type.sans(Size.control, FontWeight.SemiBold)
    Row(
        Modifier.background(ground, RoundedCornerShape(Rounded.card)).padding(if (hasGround) 2.dp else 0.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp)
    ) {
        for ((value, title) in choices) {
            val isOn = chosen == value
            Box(
                Modifier.height(if (hasGround) 40.dp else Size.row).press { choose(value) }
                    .semantics { selected = isOn }.padding(vertical = if (hasGround) 0.dp else 6.dp)
                    .background(if (isOn) picked else Color.Transparent, RoundedCornerShape(Rounded.control))
                    .padding(horizontal = 11.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(title, Modifier.clearAndSetSemantics {}, style = bold, color = Color.Transparent)
                Text(title, style = if (isOn) bold else Type.control, color = if (isOn) look.text else look.quiet)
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
    Box(Modifier.width(Size.row).background(if (isOn) look.text else look.raise3, CircleShape).padding(3.dp)) {
        Spacer(Modifier.offset(x = position).size(20.dp).background(if (isOn) look.ink else look.quiet, CircleShape))
    }
}

@Composable
fun Within(title: String) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon("corner-left-up", 12.dp, look.faint)
        Text(title, style = Type.besideTitle, color = look.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
fun PullRequestIcon(pr: JSONObject) {
    Icon(pr.getString("icon"), 12.dp, LocalLook.current.colour(pr.getString("tone")))
}

@Composable
fun PlainButton(words: String, says: String? = null, action: () -> Unit) {
    val look = LocalLook.current
    Box(
        Modifier.heightIn(min = Size.row).background(look.raise2, RoundedCornerShape(Rounded.control))
            .press(action = action).semantics { if (says != null) contentDescription = says }
            .padding(horizontal = 14.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(words, style = Type.control, color = look.text)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Sheet(
    dismiss: () -> Unit,
    large: Boolean = false,
    handle: Boolean = true,
    content: @Composable ColumnScope.() -> Unit
) {
    val look = LocalLook.current
    ModalBottomSheet(
        onDismissRequest = dismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = large),
        shape = RoundedCornerShape(topStart = Rounded.popup, topEnd = Rounded.popup),
        containerColor = if (large) look.ink else look.pop,
        contentColor = look.text,
        scrimColor = look.deep.copy(alpha = if (look.isDark) 0.6f else 0.4f),
        tonalElevation = 0.dp,
        dragHandle = if (!handle) null else ({
            Spacer(Modifier.padding(vertical = 10.dp).size(36.dp, 4.dp).background(look.bar, CircleShape))
        })
    ) {
        val window = (LocalView.current.parent as? DialogWindowProvider)?.window
        SideEffect { window?.bars(look) }
        content()
    }
}
