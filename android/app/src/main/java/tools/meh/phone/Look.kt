package tools.meh.phone

import androidx.compose.runtime.staticCompositionLocalOf

val LocalLook = staticCompositionLocalOf { Look.mehDark }

val Look.underWhite get() = if (isDark) raise3 else text

fun Look.colour(tone: String) = when (tone) {
    "open" -> open
    "failed" -> failed
    "queued" -> needsYou
    "merged" -> merged
    else -> quiet
}
