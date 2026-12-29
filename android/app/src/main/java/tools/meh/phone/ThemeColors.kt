package tools.meh.phone

import androidx.compose.runtime.staticCompositionLocalOf

val LocalLook = staticCompositionLocalOf { Look.mehDark }

fun Look.colour(tone: String) = when (tone) {
    "open" -> open
    "failed" -> failed
    "queued" -> needsYou
    "merged" -> merged
    else -> quiet
}

fun Look.pageUnread(tone: String) = when (tone) {
    "bad" -> failed
    "warn" -> needsYou
    "good" -> added
    else -> news
}

fun Look.projectTint(index: Int) = when (index.mod(6)) {
    0 -> project0Bg to project0Fg
    1 -> project1Bg to project1Fg
    2 -> project2Bg to project2Fg
    3 -> project3Bg to project3Fg
    4 -> project4Bg to project4Fg
    else -> project5Bg to project5Fg
}
