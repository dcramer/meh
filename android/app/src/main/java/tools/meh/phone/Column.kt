package tools.meh.phone

import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

data class ReadingColumn(val margin: Dp, val padding: Dp) {
    val bottomGap get() = margin - padding

    companion object {
        val reading = 700.dp
        val narrow = ReadingColumn(16.dp, 10.dp)
        val wide = ReadingColumn(24.dp, 12.dp)

        fun within(width: Dp) = if (width <= 520.dp) narrow else wide
    }
}
