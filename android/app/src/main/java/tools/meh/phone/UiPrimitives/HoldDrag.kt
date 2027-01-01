package tools.meh.phone

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.layout.LayoutCoordinates

interface HoldDrag {
    fun onStart(at: Offset)
    fun onMove(to: Offset)
    fun onEnd(isDropped: Boolean)
}

class Hold(private val downMs: Long, private val at: Offset, private val longPressMs: Long, private val slop: Float) {
    var movedAfterMs: Long? = null
        private set
    val movedTooEarly get() = movedAfterMs?.let { it < longPressMs } == true

    fun record(ms: Long, finger: Offset) {
        if (movedAfterMs == null && (finger - at).getDistance() > slop) movedAfterMs = ms - downMs
    }
}

internal class LongPressState {
    var isActive = false
    var coordinates: LayoutCoordinates? = null

    fun toRoot(at: Offset) = coordinates?.takeIf { it.isAttached }?.localToRoot(at) ?: at
}

internal suspend fun PointerInputScope.detectDragAfterHold(longPress: LongPressState, current: () -> HoldDrag?) =
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        longPress.isActive = false
        val drag = current() ?: return@awaitEachGesture
        val hold = Hold(down.uptimeMillis, down.position, viewConfiguration.longPressTimeoutMillis, viewConfiguration.touchSlop)
        var isDragging = false
        var isDropped = false
        try {
            while (true) {
                val finger = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
                if (!finger.pressed) {
                    isDropped = !finger.isConsumed
                    break
                }
                if (!isDragging) {
                    for (past in finger.historical) hold.record(past.uptimeMillis, past.position)
                    hold.record(finger.uptimeMillis, finger.position)
                    if (hold.movedTooEarly) break
                    if (hold.movedAfterMs == null || !longPress.isActive) continue
                    isDragging = true
                    drag.onStart(longPress.toRoot(down.position))
                }
                finger.consume()
                drag.onMove(longPress.toRoot(finger.position))
            }
        } finally {
            if (isDragging || (longPress.isActive && hold.movedTooEarly)) drag.onEnd(isDropped && isDragging)
        }
    }
