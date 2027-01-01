package tools.meh.phone

import org.junit.Assert.assertEquals
import org.junit.Test

class RowDragTest {
    private val ids = listOf("a", "b", "c", "d")

    private fun slots(vararg ids: String) = ids.mapIndexed { at, id -> Slot(id, at * 100, 100) }

    private fun below(id: String, top: Float, visible: List<Slot>, ids: List<String> = this.ids, before: String? = null) =
        rowBelow(visible.first { it.id == id }, top, visible, ids, before)

    @Test
    fun `a row takes a place once it passes the middle of the one that has it`() {
        val all = slots("a", "b", "c", "d")
        assertEquals("b", below("a", 50f, all))
        assertEquals("c", below("a", 51f, all))
        assertEquals(null, below("a", 300f, all))
        assertEquals("c", below("d", 249f, all))
        assertEquals("a", below("d", 0f, all))
    }

    @Test
    fun `a row stays where it is when the one below it goes`() {
        assertEquals("d", below("a", 100f, slots("b", "a", "d"), listOf("a", "b", "d"), before = "c"))
    }

    @Test
    fun `rows off the screen are never passed`() {
        assertEquals("b", below("a", 0f, slots("a"), before = "b"))
        assertEquals("d", below("b", 100f, slots("b", "c")))
        assertEquals("b", below("c", 0f, slots("b", "c")))
    }
}
