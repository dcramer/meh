package tools.meh.phone

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.positionInRoot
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
    var listCoordinates: LayoutCoordinates? = null
    var reducesMotion = false
    private var section = ""
    private var before by mutableStateOf<String?>(null)
    private var isDragging = false
    private var grabbedAt = 0f
    private var top by mutableFloatStateOf(0f)
    private var settling: Job? = null

    private val rows get() = gateway.state.rows("sections").firstOrNull { it.str("id") == section }?.rows("rows").orEmpty()

    fun rowsOf(section: JSONObject): List<JSONObject> {
        val rows = section.rows("rows")
        val dragged = rows.firstOrNull { it.str("id") == row } ?: return rows
        val others = rows - dragged
        val at = others.indexOfFirst { it.str("id") == before }.takeIf { it >= 0 } ?: others.size
        return others.take(at) + dragged + others.drop(at)
    }

    fun begin(id: String, section: String, at: Offset) {
        if (isDragging) return
        settling?.cancel()
        row = null
        this.section = section
        val slot = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == id } ?: return
        before = rows.map { it.str("id") }.let { it.getOrNull(it.indexOf(id) + 1) }
        grabbedAt = inList(at) - slot.offset
        top = slot.offset.toFloat()
        row = id
        isDragging = true
    }

    fun move(to: Offset) {
        if (isDragging) moveTo(inList(to) - grabbedAt)
    }

    fun drop() {
        if (!isDragging) return
        moveTo(top)
        isDragging = false
        val items = rows.associate { it.str("id") to it.obj("item") }
        val shown = gateway.state
        gateway.ask("drop_in_sidebar", "item" to items[row], "section" to section, "before" to items[before])
        settling = scope.launch {
            val slot = slot()
            if (slot != null && !reducesMotion) animate(top, slot.toFloat(), animationSpec = tween(Motion.quick, easing = Motion.curve)) { y, _ -> top = y }
            snapshotFlow { gateway.state }.first { it !== shown }
            row = null
        }
    }

    fun cancel() {
        if (!isDragging) return
        isDragging = false
        row = null
    }

    fun y(within: LayoutCoordinates): Float {
        val list = listCoordinates?.takeIf { it.isAttached } ?: return 0f
        return top + list.positionInRoot().y - within.positionInRoot().y
    }

    private fun inList(at: Offset) = at.y - (listCoordinates?.takeIf { it.isAttached }?.positionInRoot()?.y ?: 0f)

    private fun slot() = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == row }?.offset

    private fun moveTo(at: Float) {
        val ids = rows.map { it.str("id") }
        val visible = list.layoutInfo.visibleItemsInfo.filter { it.key in ids }.map { Slot(it.key as String, it.offset, it.size) }
        val own = visible.firstOrNull { it.id == row } ?: return
        top = at.coerceIn(visible.first().top.toFloat(), (visible.last().bottom - own.height).toFloat())
        val next = rowBelow(own, top, visible, ids, before)
        if (next == before) return
        before = next
        list.requestScrollToItem(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)
        haptics.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick)
    }
}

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
