package tools.meh.phone

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.view.View
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import org.json.JSONObject

internal data class Tones(val light: Color, val dark: Color, val focus: Color)

internal val Look.tones get() = if (isDark) Tones(text, deep, focus) else Tones(ink, text, focus)

internal class Marks(context: Context) : View(context) {
    private val density = resources.displayMetrics.density
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeJoin = Paint.Join.ROUND }
    var tones = Look.mehDark.tones
        set(value) {
            if (field != value) invalidate()
            field = value
        }
    var drawn: JSONObject? = null
        set(value) {
            field = value
            invalidate()
        }

    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    private fun with(colour: Color, by: Float, width: Float = 0f): Paint {
        paint.color = colour.copy(alpha = by.coerceIn(0f, 1f)).toArgb()
        paint.style = if (width > 0) Paint.Style.STROKE else Paint.Style.FILL
        paint.strokeWidth = width * density
        return paint
    }

    override fun onDraw(canvas: Canvas) {
        val drawn = drawn ?: return
        drawn.obj("note")?.let { note ->
            val holes = note.outlines("holes", density)
            holes.fillType = Path.FillType.EVEN_ODD
            canvas.drawPath(holes, with(tones.dark, note.float("dims")))
            canvas.drawPath(note.outlines("lines", density), with(tones.light, 1f, 2f))
        }
        drawn.obj("agent")?.let { draws(it, canvas) }
        if (drawn.str("mode") == Mode.Interact.id) {
            val round = Rounded.control.value * density
            val edge = density
            canvas.drawRoundRect(edge, edge, width - edge, height - edge, round - edge, round - edge, with(tones.focus, 1f, 2f))
        }
    }

    private fun draws(agent: JSONObject, canvas: Canvas) {
        for (ring in agent.rows("rings")) {
            val (x, y) = ring.float("x") * density to ring.float("y") * density
            val (radius, by) = ring.float("radius") to ring.float("by")
            canvas.drawCircle(x, y, (radius - 1) * density, with(tones.dark, 0.55f * by, 5f))
            canvas.drawCircle(x, y, (radius - 1) * density, with(tones.light, by, 2f))
        }
        val arrow = Path().apply { adds(agent.getJSONArray("arrow"), density) }
        val by = agent.float("by")
        canvas.drawPath(arrow, with(tones.dark, 0.3f * by, 5f))
        canvas.drawPath(arrow, with(tones.light, by, 3f))
        canvas.drawPath(arrow, with(tones.dark, by))
    }
}
