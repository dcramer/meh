package tools.meh.phone

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.core.graphics.toColorInt
import org.json.JSONObject

private val widest = 600.dp
private val widestRowOfAFew = 380.dp
private val headlineOnOneLine = 496.dp
private val rail = 2.dp

@Composable
internal fun CreditsScreen(theme: Theme, back: () -> Unit, openLicenses: () -> Unit) {
    val look = LocalLook.current
    val all = remember(theme, look.isDark) {
        Native.credits(JSONObject().put("for", "credits").put("theme", theme.slug).put("dark", look.isDark))
    }
    SettingsPage("Credits", back) {
        BoxWithConstraints(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            val room = minOf(maxWidth, widest)
            val columns = all.rows("columns").last { it.getInt("from") <= room.value }
            Column(Modifier.widthIn(max = widest).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                val headline = all.strings("headline")
                Icon(Icons.meh, 44.dp, look.text)
                Words(headline.joinToString(if (room >= headlineOnOneLine) " " else "\n"),
                    slab(32.sp, 38.sp), Modifier.padding(top = 16.dp, bottom = 8.dp).semantics { heading() })
                Words(all.str("thanks"), Type.control, color = look.quiet)
                Section("Starring")
                AFew(all.rows("starring")) {
                    Icon(it.str("icon"), 26.dp, look.text)
                    Words(it.str("name"), name, Modifier.padding(top = 8.dp))
                    Words(it.str("by"), maker, color = look.quiet)
                }
                Section("Crew")
                Rows(all.rows("crew"), columns.getInt("crew"), 24.dp, 12.dp) { Job(it) }
                Section("Wardrobe")
                Wardrobe(all, columns.getInt("wardrobe"))
                Section("Lettering", below = 12.dp)
                AFew(all.rows("lettering")) {
                    val specimen = if (it.bool("is_slab")) slab(26.sp, TextUnit.Unspecified) else Type.sans(28.sp, FontWeight.SemiBold)
                    Words(it.str("name"), specimen, Modifier.height(44.dp).paddingFromBaseline(top = 34.dp))
                    Words(it.str("by"), maker, Modifier.padding(top = 4.dp), look.quiet)
                }
                Row(
                    Modifier.padding(top = 32.dp).heightIn(min = Size.row).press(action = openLicenses),
                    horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically
                ) {
                    Words(all.str("all_licenses"), Type.sans(Size.control, FontWeight.SemiBold))
                    Icon("chevron-right", 14.dp)
                }
            }
        }
    }
}

private val job = Type.sans(Size.note, FontWeight.Medium).copy(lineHeight = 16.sp)
private val name = Type.sans(Size.control, FontWeight.SemiBold).copy(lineHeight = 20.sp)
private val maker = Type.sans(Size.label).copy(lineHeight = 17.sp)

private fun slab(size: TextUnit, line: TextUnit) =
    Type.greeting.copy(fontSize = size, lineHeight = line, letterSpacing = (-0.03).em)

@Composable
private fun Words(words: String, style: TextStyle, modifier: Modifier = Modifier, color: Color = LocalLook.current.text) {
    Text(words, modifier, style = style, color = color, textAlign = TextAlign.Center)
}

@Composable
private fun Section(name: String, below: Dp = 18.dp) {
    Words(name, slab(16.sp, 22.sp).copy(letterSpacing = (-0.02).em),
        Modifier.padding(top = 40.dp, bottom = below).semantics { heading() })
}

@Composable
private fun AFew(all: List<JSONObject>, one: @Composable ColumnScope.(JSONObject) -> Unit) {
    Row(Modifier.widthIn(max = widestRowOfAFew).fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
        for (it in all) Column(
            Modifier.weight(1f).semantics(mergeDescendants = true) {}, horizontalAlignment = Alignment.CenterHorizontally
        ) { one(it) }
    }
}

@Composable
private fun Rows(
    all: List<JSONObject>,
    inARow: Int,
    between: Dp,
    gutter: Dp,
    behind: @Composable BoxScope.() -> Unit = {},
    one: @Composable ColumnScope.(JSONObject) -> Unit
) {
    Column(verticalArrangement = Arrangement.spacedBy(between)) {
        for (row in all.chunked(inARow)) Box {
            behind()
            Row(horizontalArrangement = Arrangement.spacedBy(gutter)) {
                for (it in row) Column(
                    Modifier.weight(1f).semantics(mergeDescendants = true) {},
                    horizontalAlignment = Alignment.CenterHorizontally
                ) { one(it) }
            }
        }
    }
}

@Composable
private fun Job(it: JSONObject) {
    val quiet = LocalLook.current.quiet
    Words(it.str("job"), job, Modifier.padding(bottom = 2.dp), quiet)
    for (project in it.strings("projects")) Words(project, name)
    Words(it.str("by"), maker, Modifier.padding(top = 1.dp), quiet)
}

@Composable
private fun Wardrobe(all: JSONObject, inARow: Int) {
    val shirt = all.getJSONObject("shirt")
    val hangsFrom = shirt.getDouble("rail").dp - rail / 2
    val steel = colour(all.str("rail"))
    val behind: @Composable BoxScope.() -> Unit = {
        Spacer(Modifier.padding(top = hangsFrom).fillMaxWidth().height(rail).background(steel, RoundedCornerShape(1.dp)))
    }
    Rows(all.rows("wardrobe"), inARow, 20.dp, 0.dp, behind) {
        Shirt(it.rows("cloth"), shirt)
        Words(it.str("name"), name, Modifier.padding(top = 6.dp))
        Words(it.str("by"), maker, Modifier.heightIn(min = 17.dp), LocalLook.current.quiet)
    }
}

@Composable
private fun Shirt(cloth: List<JSONObject>, size: JSONObject) {
    val pieces = remember(cloth) {
        cloth.map { piece ->
            val style = if (piece.isNull("width")) Fill else
                Stroke(piece.getDouble("width").toFloat(), cap = StrokeCap.Round, join = StrokeJoin.Round)
            Triple(PathParser().parsePathString(piece.str("path")).toPath(), colour(piece.str("colour")), style)
        }
    }
    Canvas(Modifier.size(size.getDouble("width").dp, size.getDouble("height").dp)) {
        scale(density, density, Offset.Zero) {
            for ((path, colour, style) in pieces) drawPath(path, colour, style = style)
        }
    }
}

private fun colour(hex: String) = Color(hex.toColorInt())
