package tools.meh.phone

import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp

object Size {
    val title = 22.sp
    val body = 15.sp
    val control = 14.sp
    val note = 12.sp
    val name = 20.sp
    val barTitle = 17.sp
    val threadTitle = 16.sp
    val besideTitle = 13.sp
    val greeting = 32.sp
    val row = 44.dp
    val thread = 44.dp
    val needsYouThread = 61.dp
    val project = 40.dp
    val betweenThreads = 1.dp
    val aboveProject = 14.dp
    val aboveSection = 4.dp
    val projectTile = 24.dp
    val bar = 52.dp
    val icon = 16.dp
    val iconAlone = 20.dp
    val markColumn = 18.dp
}

private const val LARGE_TEXT = 1.3f

val Density.isLargeText get() = fontScale > LARGE_TEXT

val Dp.grown: Dp
    @Composable get() = this * LocalDensity.current.fontScale.coerceAtLeast(1f)

data class TalkSize(val height: Dp, val words: TextUnit) {
    val around get() = (height - Size.row) / 2
    val within get() = height - 12.dp
    val font get() = Type.sans(words, FontWeight.SemiBold)

    companion object {
        val onItsOwn = TalkSize(56.dp, 18.sp)
        val besideOthers = TalkSize(48.dp, 17.sp)
    }
}

val LocalTalkSize = staticCompositionLocalOf { TalkSize.onItsOwn }

object Face {
    val sans = FontFamily(
        Font(R.font.geist_regular),
        Font(R.font.geist_medium, FontWeight.Medium),
        Font(R.font.geist_semibold, FontWeight.SemiBold)
    )
    val mono = FontFamily(
        Font(R.font.geistmono_regular),
        Font(R.font.geistmono_semibold, FontWeight.SemiBold)
    )
    val slab = FontFamily(Font(R.font.besley_extrabold, FontWeight.ExtraBold))
}

object Type {
    fun sans(size: TextUnit, weight: FontWeight = FontWeight.Normal) =
        TextStyle(fontFamily = Face.sans, fontSize = size, fontWeight = weight)

    fun mono(size: TextUnit, weight: FontWeight = FontWeight.Normal) =
        TextStyle(fontFamily = Face.mono, fontSize = size, fontWeight = weight)

    val pageTitle = sans(Size.title, FontWeight.SemiBold)
    val heading = sans(Size.body, FontWeight.SemiBold)
    val barTitle = sans(Size.barTitle, FontWeight.SemiBold)
    val threadTitle = sans(Size.threadTitle)
    val besideTitle = sans(Size.besideTitle)
    val reading = sans(Size.body)
    val control = sans(Size.control)
    val figures = control.copy(fontFeatureSettings = "tnum")
    val note = sans(Size.note)
    val code = mono(Size.control)
    val greeting = TextStyle(fontFamily = Face.slab, fontSize = Size.greeting, fontWeight = FontWeight.ExtraBold)
    val name = greeting.copy(fontSize = Size.name, letterSpacing = (-0.03).em)
}
