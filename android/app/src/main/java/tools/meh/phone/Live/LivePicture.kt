package tools.meh.phone

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Outline
import android.graphics.SurfaceTexture
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.TextureView
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewOutlineProvider
import android.widget.FrameLayout
import android.widget.ImageView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlin.math.hypot
import kotlin.math.roundToInt
import org.json.JSONObject

private const val HOLDS_AFTER = 300L
private const val MAP_AGAIN_AFTER = 400L

@SuppressLint("ViewConstructor")
internal class LivePicture(context: Context, asks: (JSONObject) -> JSONObject?, uses: (JSONObject) -> Unit) :
    FrameLayout(context), TextureView.SurfaceTextureListener {
    var texture by mutableStateOf<SurfaceTexture?>(null)
        private set
    var hasPicture by mutableStateOf(false)
        private set
    var small by mutableStateOf<Bitmap?>(null)
        private set
    var covered = 0
        set(value) {
            if (field == value) return
            field = value
            takesRoom()
        }
    val glass = Glass(asks)
    val keys = Keys(context, uses)
    private val marks = Marks(context)
    private val video = TextureView(context)
    private val picture = ImageView(context)
    private val frame = FrameLayout(context)
    private val density = resources.displayMetrics.density
    private val config = ViewConfiguration.get(context)
    private var latest: Bitmap? = null
    private var kept: Bitmap? = null
    private var latestSize = 0 to 0
    private var wide = 0
    private var high = 0
    private var isStill = false
    private var goesOn = false
    private var lastX = 0f
    private var lastY = 0f
    private var tracker: VelocityTracker? = null
    private var held = false
    private var moved = false
    private var pinching = false

    init {
        video.surfaceTextureListener = this
        picture.scaleType = ImageView.ScaleType.FIT_XY
        frame.apply {
            addView(video)
            addView(picture)
            pivotX = 0f
            pivotY = 0f
            clipToOutline = true
            outlineProvider = Round { Rounded.control.value * density / scaleX }
        }
        clipToOutline = true
        outlineProvider = Round { Rounded.control.value * density }
        addView(frame, 1, 1)
        addView(marks)
        addView(keys, 1, 1)
    }

    private class Round(private val by: () -> Float) : ViewOutlineProvider() {
        override fun getOutline(view: View, outline: Outline) = outline.setRoundRect(0, 0, view.width, view.height, by())
    }

    fun looksLike(tones: Tones) {
        marks.tones = tones
    }

    override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) {
        texture = surface
    }

    override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
        texture = null
        return true
    }

    override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) = Unit

    override fun onSurfaceTextureUpdated(surface: SurfaceTexture) = drawsTheMap()

    private val mapping = Runnable {
        if (wide < 1 || high < 1 || latest != null) return@Runnable
        val by = minOf(MAP_WIDE.value / wide, MAP_HIGH.value / high) * density
        small = video.getBitmap((wide * by).roundToInt().coerceAtLeast(1), (high * by).roundToInt().coerceAtLeast(1))
    }
    private var isMapping = false

    private fun drawsTheMap() {
        if (isMapping || glass.looks) return
        isMapping = true
        postDelayed({
            isMapping = false
            mapping.run()
        }, if (small == null) 0 else MAP_AGAIN_AFTER)
    }

    fun opens(vararg which: Pair<String, Any?>) {
        does("opens", *which)
        takesRoom()
        if (wide > 0) does("shows", "width" to wide, "height" to high)
    }

    fun show(bitmap: Bitmap?, width: Int, height: Int) {
        latest = bitmap
        if (bitmap != null) small = bitmap
        latestSize = width to height
        hasPicture = true
        if (!isStill) showsLatest()
    }

    private fun showsLatest() {
        if (picture.drawable == null || kept !== latest) presents(latest)
        if (latestSize != wide to high) {
            wide = latestSize.first
            high = latestSize.second
            frame.layoutParams = LayoutParams(wide, high)
            does("shows", "width" to wide, "height" to high)
        }
    }

    private fun presents(bitmap: Bitmap?) {
        kept = bitmap
        picture.setImageBitmap(bitmap)
    }

    fun snapshot(): Bitmap? = kept ?: if (hasPicture) video.getBitmap(wide, high) else null

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) = takesRoom()

    private fun takesRoom() {
        if (width < 1 || height < 1) return
        does("takes_room", "width" to width / density, "height" to height / density, "covered" to covered / density)
    }

    fun does(what: String, vararg with: Pair<String, Any?>) {
        val drawn = glass.does(what, *with) ?: return
        val stays = drawn.obj("note")?.bool("is_still") == true
        if (stays && !isStill && kept == null) presents(snapshot())
        val goesLive = isStill && !stays
        isStill = stays
        drawn.obj("view")?.let {
            val scale = it.float("zoom") * density
            frame.translationX = it.float("x") * density
            frame.translationY = it.float("y") * density
            if (frame.scaleX != scale) {
                frame.scaleX = scale
                frame.scaleY = scale
                frame.invalidateOutline()
            }
        }
        marks.drawn = drawn
        if (drawn.bool("goes_on") && !goesOn) {
            goesOn = true
            postOnAnimation(next)
        }
        if (goesLive) showsLatest()
    }

    private val next = Runnable {
        goesOn = false
        does("goes")
    }

    private fun at(what: String, x: Float, y: Float, vararg with: Pair<String, Any?>) =
        does(what, "x" to x / density, "y" to y / density, *with)

    private fun drags(phase: String, x: Float, y: Float, dx: Float = 0f, dy: Float = 0f) =
        at("drags", x, y, "is" to phase, "dx" to dx / density, "dy" to dy / density)

    private val hold = Runnable {
        held = true
        performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
        at("holds", lastX, lastY, "is" to "begins")
    }

    private val pinch = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScaleBegin(detector: ScaleGestureDetector): Boolean {
            lastX = detector.focusX
            lastY = detector.focusY
            return true
        }

        override fun onScale(detector: ScaleGestureDetector): Boolean {
            at("pinches", detector.focusX, detector.focusY, "by" to detector.scaleFactor,
                "dx" to (detector.focusX - lastX) / density, "dy" to (detector.focusY - lastY) / density)
            lastX = detector.focusX
            lastY = detector.focusY
            return true
        }
    }).apply { isQuickScaleEnabled = false }

    private fun release(speedX: Float = 0f, speedY: Float = 0f) {
        removeCallbacks(hold)
        if (held) at("holds", lastX, lastY, "is" to "ends")
        if (moved) drags("ends", lastX, lastY, speedX, speedY)
        held = false
        moved = false
        tracker?.recycle()
        tracker = null
    }

    fun stop() {
        release()
        does("stops")
        keys.show(false)
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!isEnabled || !hasPicture || event.action != MotionEvent.ACTION_SCROLL) return super.onGenericMotionEvent(event)
        val across = event.getAxisValue(MotionEvent.AXIS_HSCROLL) * config.scaledHorizontalScrollFactor
        val down = event.getAxisValue(MotionEvent.AXIS_VSCROLL) * config.scaledVerticalScrollFactor
        val zooms = event.metaState and (KeyEvent.META_CTRL_ON or KeyEvent.META_META_ON) != 0
        at("scrolls", event.x, event.y, "dx" to across / density, "dy" to down / density, "zooms" to zooms)
        return true
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!isEnabled && glass.note != null) {
            if (event.actionMasked == MotionEvent.ACTION_UP) does("closes")
            return true
        }
        if (!isEnabled || !hasPicture) return false
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            parent.requestDisallowInterceptTouchEvent(true)
            lastX = event.x
            lastY = event.y
            pinching = false
            tracker = VelocityTracker.obtain()
            at("lands", event.x, event.y)
            if (glass.mode == Mode.Interact) postDelayed(hold, HOLDS_AFTER)
        }
        pinch.onTouchEvent(event)
        tracker?.addMovement(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_POINTER_DOWN -> {
                release()
                pinching = true
            }
            MotionEvent.ACTION_MOVE -> if (!pinching) {
                val dx = event.x - lastX
                val dy = event.y - lastY
                if (held) {
                    at("holds", event.x, event.y, "is" to "moves")
                } else {
                    if (!moved && hypot(dx, dy) < config.scaledTouchSlop) return true
                    if (moved) {
                        drags("moves", event.x, event.y, dx, dy)
                    } else {
                        removeCallbacks(hold)
                        moved = true
                        drags("begins", event.x, event.y)
                    }
                }
                lastX = event.x
                lastY = event.y
            }
            MotionEvent.ACTION_UP -> {
                val isTap = !held && !moved && !pinching
                lastX = event.x
                lastY = event.y
                val speed = tracker?.takeIf { moved }?.apply {
                    computeCurrentVelocity(1000, config.scaledMaximumFlingVelocity.toFloat())
                }
                release(speed?.xVelocity ?: 0f, speed?.yVelocity ?: 0f)
                if (isTap) performClick()
            }
            MotionEvent.ACTION_CANCEL -> release()
        }
        return true
    }

    override fun performClick(): Boolean {
        super.performClick()
        if (!hasPicture || !isEnabled) return false
        at("taps", lastX, lastY)
        return true
    }
}
