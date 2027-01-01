package tools.meh.phone

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.toRect
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.unit.toSize
import kotlin.math.roundToInt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import org.json.JSONObject

internal class RowDrag(
    private val gateway: Gateway,
    private val list: LazyListState,
    private val haptics: HapticFeedback,
    private val scope: CoroutineScope
) {
    var row by mutableStateOf<String?>(null)
        private set
    var over by mutableStateOf<String?>(null)
        private set
    var listCoordinates: LayoutCoordinates? = null
    var reducesMotion = false
    private var section = ""
    private var before by mutableStateOf<String?>(null)
    private var isDragging = false
    private var grabbedAt = 0f
    private var finger = Offset.Zero
    private var top by mutableFloatStateOf(0f)
    private var settling: Job? = null

    private val sections get() = gateway.state.rows("sections")
    private val rows: List<JSONObject> get() = sections.firstOrNull { it.str("id") == section }?.rows("rows").orEmpty()

    fun rowsOf(section: JSONObject): List<JSONObject> {
        val rows = section.rows("rows")
        val dragged = rows.firstOrNull { it.str("id") == row && canReorder(it) } ?: return rows
        val others = rows - dragged
        val at = others.indexOfFirst { it.str("id") == before }.takeIf { it >= 0 } ?: others.size
        return others.take(at) + dragged + others.drop(at)
    }

    fun begin(id: String, section: String, at: Offset) {
        if (isDragging) return
        settling?.cancel()
        end()
        this.section = section
        val slot = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == id } ?: return
        before = rows.map { it.str("id") }.let { it.getOrNull(it.indexOf(id) + 1) }
        finger = inList(at)
        grabbedAt = finger.y - slot.offset
        top = slot.offset.toFloat()
        row = id
        isDragging = true
    }

    fun move(to: Offset) {
        if (!isDragging) return
        finger = inList(to)
        moveTo(finger.y - grabbedAt)
    }

    fun drop() {
        if (!isDragging) return
        val space = over
        if (space == null) moveTo(top)
        isDragging = false
        val items = rows.associate { it.str("id") to it.obj("item") }
        val shown = gateway.state
        if (space == null) gateway.ask("drop_in_sidebar", "item" to items[row], "section" to section, "before" to items[before])
        else gateway.ask("drop_on_space", "thread" to threadOf(row), "space" to threadOf(space))
        settling = scope.launch {
            val slot = slot().takeIf { space == null }
            if (slot != null && !reducesMotion) animate(top, slot.toFloat(), animationSpec = tween(Motion.quick, easing = Motion.curve)) { y, _ -> top = y }
            snapshotFlow { gateway.state }.first { it !== shown }
            end()
        }
    }

    fun cancel() {
        if (!isDragging) return
        isDragging = false
        end()
    }

    private fun end() {
        row = null
        over = null
    }

    fun y(within: LayoutCoordinates): Float {
        val list = listCoordinates?.takeIf { it.isAttached } ?: return 0f
        return top + list.positionInRoot().y - within.positionInRoot().y
    }

    private fun inList(at: Offset) = at - (listCoordinates?.takeIf { it.isAttached }?.positionInRoot() ?: Offset.Zero)

    private fun slot() = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == row }?.offset

    private fun threadOf(row: String?) =
        sections.flatMap { it.rows("rows") }.firstOrNull { it.str("id") == row }?.str("thread")

    private fun spaceUnderFinger(spaces: List<String>): String? {
        val isInList = listCoordinates?.size?.toSize()?.toRect()?.contains(finger) == true
        val items = list.layoutInfo.visibleItemsInfo.takeIf { isInList }.orEmpty()
        return items.firstOrNull { it.key in spaces && finger.y >= it.offset && finger.y < it.offset + it.size }?.key as String?
    }

    private fun moveTo(at: Float) {
        val ids = rows.map { it.str("id") }
        val visible = list.layoutInfo.visibleItemsInfo.filter { it.key in ids }.map { Slot(it.key as String, it.offset, it.size) }
        val own = visible.firstOrNull { it.id == row } ?: return
        val dragged = rows.first { it.str("id") == row }
        val adopters = dragged.strings("adopters")
        val spaces = sections.flatMap { it.rows("rows") }.filter { it.str("thread") in adopters }.map { it.str("id") }
        val start = if (spaces.isEmpty()) visible.first().top.toFloat() else Float.NEGATIVE_INFINITY
        val end = if (canReorder(dragged)) visible.last().bottom - own.height else own.top
        top = at.coerceIn(start, end.toFloat())
        val space = spaceUnderFinger(spaces)
        if (space != over) {
            over = space
            haptics.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick)
        }
        if (!canReorder(dragged)) return
        val next = rowBelow(own, top, visible, ids, before)
        if (next == before) return
        before = next
        list.requestScrollToItem(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)
        haptics.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick)
    }
}

private fun canReorder(row: JSONObject) = row.rows("moves").isNotEmpty()

internal fun canDrag(row: JSONObject) = canReorder(row) || row.strings("adopters").isNotEmpty()

internal class Slot(val id: String, val top: Int, val height: Int) {
    val bottom get() = top + height
    val middle get() = top + height / 2f
}

internal fun rowBelow(dragged: Slot, top: Float, visible: List<Slot>, ids: List<String>, before: String?): String? {
    val (above, below) = (visible - dragged).partition { if (it.top < dragged.top) it.middle <= top else it.middle < top + dragged.height }
    val last = above.lastOrNull() ?: return if (below.isEmpty()) before else below.first().id
    val others = ids - dragged.id
    return others.getOrNull(others.indexOf(last.id) + 1)
}

internal fun Modifier.followsFinger(drag: RowDrag) = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints)
    layout(placeable.width, placeable.height) {
        placeable.place(0, coordinates?.let(drag::y)?.roundToInt() ?: 0)
    }
}

@Composable
internal fun rememberRowDrag(gateway: Gateway, list: LazyListState, haptics: HapticFeedback): RowDrag {
    val scope = rememberCoroutineScope()
    val drag = remember(gateway, list, haptics) { RowDrag(gateway, list, haptics, scope) }
    drag.reducesMotion = LocalStill.current
    return drag
}
