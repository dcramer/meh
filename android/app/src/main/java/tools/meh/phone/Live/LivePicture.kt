package tools.meh.phone

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Outline
import android.graphics.RectF
import android.graphics.SurfaceTexture
import android.os.SystemClock
import android.view.HapticFeedbackConstants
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
import kotlin.math.ln
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import org.json.JSONObject

private const val WHEEL_FOR_A_PINCH = 667

internal class LivePicture(context: Context, private val send: (JSONObject) -> Unit) :
    FrameLayout(context), TextureView.SurfaceTextureListener {
    var texture by mutableStateOf<SurfaceTexture?>(null)
        private set
    var hasPicture by mutableStateOf(false)
        private set
    var looks = false
    val keys = Keys(context, send)
    private val video = TextureView(context)
    private val picture = ImageView(context)
    private val frame = FrameLayout(context)
    private var still: Bitmap? = null
    private var wide = 0
    private var high = 0
    private val density = resources.displayMetrics.density
    private val bounds = RectF()
    private var zoom = 1f
    private var scale = 1f
    private val config = ViewConfiguration.get(context)
    private var lastX = 0f
    private var lastY = 0f
    private var draggedX = 0f
    private var draggedY = 0f
    private var speedX = 0f
    private var speedY = 0f
    private var time = 0L
    private var tracker: VelocityTracker? = null
    private var held = false
    private var moved = false
    private var pinching = false
    private var stoppedFling = false

    init {
        video.surfaceTextureListener = this
        picture.scaleType = ImageView.ScaleType.FIT_XY
        frame.apply {
            addView(video)
            addView(picture)
            pivotX = 0f
            pivotY = 0f
            clipToOutline = true
            outlineProvider = object : ViewOutlineProvider() {
                override fun getOutline(view: View, outline: Outline) {
                    outline.setRoundRect(0, 0, view.width, view.height, Rounded.control.value * density / zoom)
                }
            }
        }
        addView(frame)
        addView(keys, 1, 1)
    }

    override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) {
        texture = surface
    }

    override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
        texture = null
        return true
    }

    override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) = Unit
    override fun onSurfaceTextureUpdated(surface: SurfaceTexture) = Unit

    fun show(bitmap: Bitmap?, width: Int, height: Int) {
        if (width != wide || height != high) {
            zoom = 1f
            wide = width
            high = height
            place()
        }
        if (still !== bitmap) {
            still = bitmap
            picture.setImageBitmap(bitmap)
        }
        hasPicture = true
    }

    fun snapshot(): Bitmap? = still ?: if (hasPicture) video.getBitmap(wide, high) else null

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) = place()

    private fun place(x: Float = bounds.left, y: Float = bounds.top) {
        if (width < 1 || height < 1 || wide < 1 || high < 1) return
        val fit = min(min(width.toFloat() / wide, height.toFloat() / high), density)
        scale = fit * zoom
        val beside = width - wide * scale
        val below = height - high * scale
        val left = if (beside >= 0) beside / 2 else x.coerceIn(beside, 0f)
        val top = if (below >= 0) 0f else y.coerceIn(below, 0f)
        bounds.set(left, top, left + wide * scale, top + high * scale)
        val w = (wide * fit).roundToInt().coerceAtLeast(1)
        val h = (high * fit).roundToInt().coerceAtLeast(1)
        val params = frame.layoutParams
        if (params.width != w || params.height != h) {
            params.width = w
            params.height = h
            frame.layoutParams = params
        }
        frame.translationX = left
        frame.translationY = top
        frame.scaleX = zoom
        frame.scaleY = zoom
        frame.invalidateOutline()
    }

    private fun x(at: Float) = ((at - bounds.left) / scale).coerceIn(0f, wide - 1f)
    private fun y(at: Float) = ((at - bounds.top) / scale).coerceIn(0f, high - 1f)

    private fun mouse(kind: String, x: Float, y: Float) {
        send(json("do" to "mouse", "is" to kind, "x" to x, "y" to y, "button" to "left", "clicks" to 1, "on" to listOf(wide, high)))
    }

    private fun move(dx: Float, dy: Float) {
        val left = bounds.left + dx
        val top = bounds.top + dy
        place(left, top)
        if (left != bounds.left || top != bounds.top) {
            send(json("do" to "wheel", "x" to draggedX, "y" to draggedY,
                "dx" to (bounds.left - left) / scale, "dy" to (bounds.top - top) / scale, "on" to listOf(wide, high)))
        }
    }

    private val hold = Runnable {
        held = true
        performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
        mouse("down", x(lastX), y(lastY))
    }

    private val fling = object : Runnable {
        override fun run() {
            val now = SystemClock.uptimeMillis()
            val elapsed = now - time
            val decay = 0.996f.pow(elapsed.toFloat())
            speedX *= decay
            speedY *= decay
            if (hypot(speedX, speedY) <= 20 * density) {
                time = 0L
                return
            }
            time = now
            move(speedX * elapsed / 1000, speedY * elapsed / 1000)
            postOnAnimation(this)
        }
    }

    private val pinch = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScaleBegin(detector: ScaleGestureDetector): Boolean {
            lastX = detector.focusX
            lastY = detector.focusY
            return true
        }

        override fun onScale(detector: ScaleGestureDetector): Boolean {
            if (looks) {
                send(json("do" to "wheel", "x" to x(detector.focusX), "y" to y(detector.focusY),
                    "dx" to 0, "dy" to -ln(detector.scaleFactor) * WHEEL_FOR_A_PINCH))
                return true
            }
            val old = zoom
            zoom = (zoom * detector.scaleFactor).coerceIn(1f, 5f)
            place(
                detector.focusX - (lastX - bounds.left) * zoom / old,
                detector.focusY - (lastY - bounds.top) * zoom / old
            )
            lastX = detector.focusX
            lastY = detector.focusY
            return true
        }
    }).apply { isQuickScaleEnabled = false }

    private fun release() {
        removeCallbacks(hold)
        if (held) mouse("up", x(lastX), y(lastY))
        held = false
        tracker?.recycle()
        tracker = null
    }

    fun stop() {
        removeCallbacks(fling)
        time = 0L
        release()
        keys.show(false)
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!isEnabled || event.action != MotionEvent.ACTION_SCROLL || !bounds.contains(event.x, event.y)) {
            return super.onGenericMotionEvent(event)
        }
        draggedX = x(event.x)
        draggedY = y(event.y)
        move(event.getAxisValue(MotionEvent.AXIS_HSCROLL) * config.scaledHorizontalScrollFactor,
            event.getAxisValue(MotionEvent.AXIS_VSCROLL) * config.scaledVerticalScrollFactor)
        return true
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!isEnabled || !hasPicture) return false
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            stoppedFling = time != 0L
            removeCallbacks(fling)
            time = 0L
            if (!bounds.contains(event.x, event.y)) return false
            parent.requestDisallowInterceptTouchEvent(true)
            lastX = event.x
            lastY = event.y
            moved = false
            pinching = false
            tracker = VelocityTracker.obtain()
            if (!looks) postDelayed(hold, 300)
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
                    mouse("moved", x(event.x), y(event.y))
                } else {
                    if (!moved && hypot(dx, dy) < config.scaledTouchSlop) return true
                    if (looks) {
                        held = true
                        mouse("down", x(lastX), y(lastY))
                        return true
                    }
                    if (!moved) {
                        removeCallbacks(hold)
                        draggedX = x(event.x)
                        draggedY = y(event.y)
                        moved = true
                    }
                    move(dx, dy)
                }
                lastX = event.x
                lastY = event.y
            }
            MotionEvent.ACTION_UP -> {
                if (moved && !pinching) tracker?.let {
                    it.computeCurrentVelocity(1000, config.scaledMaximumFlingVelocity.toFloat())
                    speedX = it.xVelocity
                    speedY = it.yVelocity
                    time = SystemClock.uptimeMillis()
                    postOnAnimation(fling)
                }
                if (!held && !moved && !pinching && !stoppedFling) {
                    lastX = event.x
                    lastY = event.y
                    performClick()
                }
                release()
            }
            MotionEvent.ACTION_CANCEL -> release()
        }
        return true
    }

    override fun performClick(): Boolean {
        super.performClick()
        if (!hasPicture || !isEnabled) return false
        val atX = x(lastX)
        val atY = y(lastY)
        if (looks) {
            send(json("do" to "point", "x" to atX, "y" to atY))
            return true
        }
        mouse("down", atX, atY)
        postDelayed({ mouse("up", atX, atY) }, 50)
        return true
    }
}
