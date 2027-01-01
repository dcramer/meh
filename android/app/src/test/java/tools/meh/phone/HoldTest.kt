package tools.meh.phone

import androidx.compose.ui.geometry.Offset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HoldTest {
    private fun hold() = Hold(downMs = 1000, at = Offset(50f, 50f), longPressMs = 400, slop = 20f)

    @Test
    fun `a swipe that arrives all at once after a stall is no hold`() {
        val hold = hold()
        for (step in 1..10) hold.record(1000L + step * 16, Offset(50f, 50f + step * 30))
        hold.record(1900, Offset(50f, 350f))
        assertTrue(hold.movedTooEarly)
    }

    @Test
    fun `a finger that stayed still starts a drag once it moves`() {
        val hold = hold()
        hold.record(1200, Offset(58f, 44f))
        hold.record(1390, Offset(50f, 69f))
        assertEquals(null, hold.movedAfterMs)
        hold.record(1400, Offset(50f, 71f))
        assertEquals(400L, hold.movedAfterMs)
        assertFalse(hold.movedTooEarly)
    }

    @Test
    fun `coming back to where it started doesn't make it a hold`() {
        val hold = hold()
        hold.record(1399, Offset(80f, 50f))
        hold.record(1500, Offset(50f, 50f))
        hold.record(1600, Offset(50f, 90f))
        assertTrue(hold.movedTooEarly)
    }
}
