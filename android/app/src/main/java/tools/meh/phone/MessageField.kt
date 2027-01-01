package tools.meh.phone

import android.view.WindowManager.LayoutParams
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.*
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.*
import androidx.compose.ui.text.input.*
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import org.json.JSONArray
import org.json.JSONObject

private fun String.byteOffset(at: Int) = encodeToByteArray(endIndex = at).size

private fun TextFieldValue.replace(start: Int, end: Int, insert: String) =
    TextFieldValue(text.replaceRange(start, end, insert), TextRange(start + insert.length))

private fun TextFieldValue.replaceBytes(at: JSONObject, insert: String): TextFieldValue {
    val bytes = text.encodeToByteArray()
    val start = bytes.decodeToString(endIndex = at.getInt("start")).length
    val end = start + bytes.decodeToString(at.getInt("start"), at.getInt("end")).length
    return replace(start, end, insert)
}

data class Marker(val start: Int, val end: Int, val kind: String)

private fun markers(words: String): List<Marker> {
    if (words.isEmpty()) return emptyList()
    val raw = Native.listMarkers(words) ?: return emptyList()
    val list = JSONArray(raw)
    val bytes = words.encodeToByteArray()
    var previous = 0
    var cursor = 0
    return List(list.length()) { i ->
        val item = list.getJSONObject(i)
        val from = item.getInt("marker_start")
        val to = item.getInt("marker_end")
        val start = cursor + bytes.decodeToString(previous, from).length
        val end = start + to - from
        previous = to
        cursor = end
        Marker(start, end, item.str("kind"))
    }
}

private fun TextFieldValue.edit(next: TextFieldValue, markers: List<Marker>): TextFieldValue {
    if (next.composition != null || next.text == text) return next
    val from = selection.min
    val to = selection.max
    if (from == to && next.text.length == text.length - 1 && next.selection.end == to - 1) {
        val marker = markers.find { it.end == to }
        if (marker != null) return replace(marker.start, marker.end, "")
    }
    if (next.text.length != text.length - (to - from) + 1 || next.text.getOrNull(from) != '\n' ||
        next.text != text.replaceRange(from, to, "\n")) return next
    val request = json("text" to text, "start" to text.byteOffset(from), "end" to text.byteOffset(to))
    val edit = Native.newline(request.toString())?.let { JSONObject(it) } ?: return next
    return replaceBytes(edit, edit.str("insert"))
}

class DrawnWords(val words: String, val markers: List<Marker>, quiet: Color) : VisualTransformation {
    val text = buildAnnotatedString {
        val typed = StringBuilder(words)
        for (item in markers) {
            val mark = when (item.kind) {
                "bullet" -> "•"
                "task_open" -> "☐\uFE0E"
                "task_done" -> "☑\uFE0E"
                else -> continue
            }
            val end = if (words[item.end - 1] == ' ') item.end - 1 else item.end
            typed.replace(item.start, end, mark.padEnd(end - item.start, '\u200B'))
        }
        append(typed.toString())
        for (item in markers) {
            val spacing = if (item.kind == "bullet") 4.sp else 1.sp
            val style = SpanStyle(color = quiet, letterSpacing = spacing, fontFeatureSettings = "tnum")
            addStyle(style, item.start, item.end)
        }
    }

    override fun filter(text: AnnotatedString): TransformedText {
        val isOurs = text.text == words && markers.isNotEmpty()
        return TransformedText(if (isOurs) this.text else text, OffsetMapping.Identity)
    }
}

@Composable
fun drawn(words: String): DrawnWords {
    val quiet = LocalLook.current.quiet
    return remember(words, quiet) { DrawnWords(words, markers(words), quiet) }
}

private const val BEHIND_THE_KEYBOARD =
    LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH or LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_ALT_FOCUSABLE_IM

private class Reviewing(val skill: JSONObject, val words: String, val at: JSONObject, val written: String)

@Composable
fun MessageField(
    gateway: Gateway,
    draft: String,
    project: String?,
    prompt: String,
    most: Int?,
    drawn: DrawnWords,
    skillsAbove: Rect,
    focus: FocusRequester
) {
    val words = drawn.words
    val look = LocalLook.current
    val cursorAtStart = gateway.draftCursorAtStart[draft]
    var field by remember {
        mutableStateOf(TextFieldValue(words, TextRange(if (cursorAtStart != null) 0 else words.length)))
    }
    val value = if (field.text == words) {
        field
    } else {
        TextFieldValue(words, TextRange(if (cursorAtStart != null) 0 else words.length))
    }
    var focused by remember { mutableStateOf(false) }
    val cursor = value.selection.takeIf { focused && it.collapsed }?.start
    var menu by remember(words, cursor, project) { mutableStateOf<JSONObject?>(null) }
    val choices = menu?.rows("choices").orEmpty()
    val usage = menu?.obj("usage")
    var chosen by remember(menu) { mutableIntStateOf(menu?.optInt("likely", -1) ?: -1) }
    var dismissedStart by remember(draft) { mutableStateOf<Int?>(null) }
    var reviewing by remember(draft) { mutableStateOf<Reviewing?>(null) }

    val scroll = rememberScrollState()
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val text = rememberTextMeasurer()
    val highest = with(LocalDensity.current) {
        remember(most, text, this) {
            most?.let { text.measure("\n".repeat(it - 1), Type.reading).size.height.toDp() } ?: Dp.Infinity
        }
    }
    LaunchedEffect(cursorAtStart, words) {
        if (cursorAtStart != null) {
            field = TextFieldValue(words, TextRange(0))
            scroll.scrollTo(0)
            gateway.draftCursorAtStart.remove(draft)
        }
    }
    LaunchedEffect(scroll.viewportSize, layout, value.selection) {
        val at = layout?.takeIf { it.layoutInput.text.length >= value.selection.end } ?: return@LaunchedEffect
        val line = at.getCursorRect(value.selection.end)
        val top = ceil(line.bottom).toInt() - scroll.viewportSize
        if (scroll.value < top) scroll.scrollTo(top) else if (scroll.value > line.top) scroll.scrollTo(line.top.toInt())
    }

    DisposableEffect(gateway, draft) {
        val speech = gateway.speech
        val editor = Speech.Field(
            draft,
            selected = { text ->
                if (focused && field.text == text) {
                    val selection = field.selection
                    json("start" to text.byteOffset(selection.min), "end" to text.byteOffset(selection.max))
                } else null
            },
            place = { text, byte ->
                val cursor = text.encodeToByteArray().decodeToString(endIndex = byte).length
                field = TextFieldValue(text, TextRange(cursor))
            }
        )
        speech.field = editor
        onDispose { if (speech.field == editor) speech.field = null }
    }

    fun type(next: TextFieldValue) {
        field = next
        if (next.text != words) gateway.type(draft, next.text)
    }

    fun dismiss() {
        dismissedStart = menu?.optInt("start")
        menu = null
    }

    fun pick(choice: JSONObject) {
        val at = menu ?: return
        menu = null
        val skill = choice.obj("review")
        if (skill == null) type(value.replaceBytes(at, choice.str("written")))
        else reviewing = Reviewing(skill, words, at, choice.str("written"))
    }

    fun isOn(reviewed: Reviewing) {
        reviewing = null
        if (words == reviewed.words) type(TextFieldValue(words).replaceBytes(reviewed.at, reviewed.written))
        focus.requestFocus()
    }

    LaunchedEffect(cursor, words, project, gateway.skillsHeard, gateway.standing, gateway.start) {
        if (cursor == null) {
            dismissedStart = null
            return@LaunchedEffect
        }
        val ask = json("ask" to "skills", "text" to words, "cursor" to words.byteOffset(cursor))
        if (project == null) ask.put("thread", draft) else ask.put("project", project)
        val read = try {
            gateway.request(ask) as? JSONObject
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            null
        }
        if (dismissedStart != read?.optInt("start")) dismissedStart = null
        menu = read.takeIf { dismissedStart == null }
    }

    Box {
        BasicTextField(
            value, { type(value.edit(it, drawn.markers)) },
            Modifier.fillMaxWidth().heightIn(max = highest).verticalScroll(scroll).focusRequester(focus).onFocusChanged { focused = it.isFocused }
                .semantics { contentDescription = "Message" }
                .onPreviewKeyEvent { event ->
                    val count = choices.size
                    if (count == 0 || event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                    val choice = choices.getOrNull(chosen)
                    when (event.key) {
                        Key.DirectionUp -> chosen = (if (chosen <= 0) count else chosen) - 1
                        Key.DirectionDown -> chosen = (chosen + 1) % count
                        Key.Escape -> dismiss()
                        Key.Enter, Key.Tab -> {
                            if (choice == null || event.key == Key.Enter && choice.bool("is_typed")) {
                                return@onPreviewKeyEvent false
                            }
                            pick(choice)
                        }
                        else -> return@onPreviewKeyEvent false
                    }
                    true
                },
            textStyle = Type.reading.copy(color = look.text),
            cursorBrush = SolidColor(look.text),
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
            onTextLayout = { layout = it },
            visualTransformation = drawn,
            decorationBox = { field ->
                Box {
                    if (words.isEmpty()) Text(prompt, color = look.quiet, style = Type.reading)
                    field()
                }
            }
        )
        if (choices.isNotEmpty() || usage != null) {
            SkillList(usage, choices, chosen, skillsAbove, ::dismiss, ::pick)
        }
        reviewing?.let { SkillReview(gateway, it.skill, { reviewing = null }) { isOn(it) } }
    }
}

@Composable
private fun SkillList(
    usage: JSONObject?, choices: List<JSONObject>, chosen: Int, box: Rect, dismiss: () -> Unit,
    pick: (JSONObject) -> Unit
) {
    val look = LocalLook.current
    val density = LocalDensity.current
    val gap = with(density) { 8.dp.roundToPx() }
    val above = remember(gap, box) {
        object : PopupPositionProvider {
            override fun calculatePosition(
                anchorBounds: IntRect,
                windowSize: IntSize,
                layoutDirection: LayoutDirection,
                popupContentSize: IntSize
            ) = IntOffset(box.left.roundToInt(), (box.top.roundToInt() - popupContentSize.height - gap).coerceAtLeast(0))
        }
    }
    val hasMarks = choices.any { it.obj("review") != null }
    Popup(above, onDismissRequest = dismiss, properties = PopupProperties(flags = BEHIND_THE_KEYBOARD)) {
        val rows = rememberLazyListState()
        LaunchedEffect(chosen) { if (chosen >= 0) rows.scrollToItem(if (usage != null && chosen > 0) chosen + 1 else chosen) }
        LazyColumn(
            Modifier.width(with(density) { box.width.toDp() }.coerceAtMost(520.dp)).heightIn(max = Size.row * 5.5f + 10.dp)
                .background(look.pop, RoundedCornerShape(Rounded.popup)).outlined(RoundedCornerShape(Rounded.popup)).padding(5.dp),
            state = rows
        ) {
            if (usage != null) item { UsageRow(usage) }
            itemsIndexed(choices) { at, skill ->
                val ground = if (at == chosen) look.buttonPointedAt else Color.Transparent
                Row(
                    Modifier.fillMaxWidth().height(Size.row)
                        .background(ground, RoundedCornerShape(Rounded.control))
                        .press { pick(skill) }.padding(horizontal = 9.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    val name = buildAnnotatedString {
                        append(skill.str("name"))
                        addStyle(SpanStyle(color = look.quiet), 0, skill.str("from").length)
                    }
                    Text(
                        name, color = look.text, style = Type.control, maxLines = 1,
                        overflow = TextOverflow.MiddleEllipsis
                    )
                    Text(
                        skill.str("about"), Modifier.weight(1f), color = if (at == chosen) look.quiet else look.faint,
                        style = Type.note, maxLines = 1, overflow = TextOverflow.Ellipsis
                    )
                    if (hasMarks) Mark(skill.obj("review"))
                }
            }
        }
    }
}

@Composable
private fun UsageRow(usage: JSONObject) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().height(Size.row).padding(horizontal = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Text(usage.str("text"), color = look.quiet, style = Type.control, maxLines = 1)
        Text(
            usage.str("about"), Modifier.weight(1f), color = look.faint,
            style = Type.note, maxLines = 1, overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun Mark(review: JSONObject?) {
    val says = when (review?.bool("has_changed")) {
        true -> "Off, needs approval"
        false -> "Not turned on yet"
        null -> ""
    }
    Box(Modifier.size(14.dp).semantics { if (says.isNotEmpty()) contentDescription = says }, Alignment.Center) {
        when (review?.bool("has_changed")) {
            true -> Dot(LocalLook.current.needsYou)
            false -> Icon("plus", 14.dp)
            null -> Unit
        }
    }
}
