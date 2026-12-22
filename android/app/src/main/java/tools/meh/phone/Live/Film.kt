package tools.meh.phone

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.view.Surface
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

private class AccessUnit(val bytes: ByteArray, val whole: Boolean) {
    private val slices = mutableListOf<IntRange>()
    var sequence: ByteBuffer? = null
    var picture: ByteBuffer? = null

    init {
        var from = 0
        var zeros = 0
        for (at in bytes.indices) {
            if (bytes[at] == 0.toByte()) {
                zeros++
                continue
            }
            if (zeros >= 2 && bytes[at] == 1.toByte()) {
                if (from != 0) part(from, at - zeros)
                from = at + 1
            }
            zeros = 0
        }
        if (from != 0) part(from, bytes.size - zeros)
    }

    private fun part(start: Int, end: Int) {
        if (end <= start) return
        fun parameter() = ByteBuffer.allocate(4 + end - start).apply {
            putInt(1)
            put(bytes, start, end - start)
            flip()
        }
        when (bytes[start].toInt() and 31) {
            7 -> sequence = parameter()
            8 -> picture = parameter()
            in 1..5 -> slices.add(start until end)
        }
    }

    val hasSlices get() = slices.isNotEmpty()

    fun writeTo(buffer: ByteBuffer) {
        buffer.clear()
        buffer.order(ByteOrder.BIG_ENDIAN)
        for (slice in slices) {
            buffer.putInt(1)
            buffer.put(bytes, slice.first, slice.last - slice.first + 1)
        }
    }
}

private data class Format(val width: Int, val height: Int, val sequence: ByteBuffer, val picture: ByteBuffer)

private const val WAITING = 3
private const val DECODES_WITHIN = 2500L

internal class Film(
    texture: SurfaceTexture,
    private val show: (Bitmap?, Int, Int) -> Unit,
    private val fallback: () -> Unit
) : MediaCodec.Callback() {
    private val surface = Surface(texture)
    private val thread = HandlerThread("meh-film").apply { start() }
    private val queue = Handler(thread.looper)
    private val ui = Handler(Looper.getMainLooper())
    private var codec: MediaCodec? = null
    private var format: Format? = null
    private var sequence: ByteBuffer? = null
    private var picture: ByteBuffer? = null
    private val available = ArrayDeque<Int>()
    private val waiting = ArrayDeque<AccessUnit>()
    private val room = Semaphore(WAITING)
    private val latest = AtomicReference<Runnable?>()
    private val stalled = Runnable { failed() }
    @Volatile private var stopped = false

    fun take(bytes: ByteArray, video: Boolean, whole: Boolean, width: Int, height: Int) {
        if (stopped || width <= 0 || height <= 0) return
        if (video) {
            if (!room.tryAcquire(DECODES_WITHIN, TimeUnit.MILLISECONDS)) return failed()
            if (stopped) return
            queue.post {
                decoding {
                    val unit = AccessUnit(bytes, whole)
                    unit.sequence?.let { sequence = it }
                    unit.picture?.let { picture = it }
                    if (unit.hasSlices) {
                        val settings = Format(width, height, checkNotNull(sequence), checkNotNull(picture))
                        if (settings != format) start(settings)
                        waiting.addLast(unit)
                        feed()
                    } else {
                        room.release()
                    }
                }
            }
        } else {
            val decode = Runnable {
                if (codec != null) reset()
                val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return@Runnable
                ui.post { if (!stopped) show(bitmap, width, height) }
            }
            if (latest.getAndSet(decode) == null) queue.post { if (!stopped) latest.getAndSet(null)?.run() }
        }
    }

    private fun start(settings: Format) {
        reset()
        format = settings
        val mime = MediaFormat.MIMETYPE_VIDEO_AVC
        val decoder = MediaCodec.createDecoderByType(mime)
        codec = decoder
        val media = MediaFormat.createVideoFormat(mime, settings.width, settings.height)
        media.setByteBuffer("csd-0", settings.sequence.duplicate())
        media.setByteBuffer("csd-1", settings.picture.duplicate())
        if (Build.VERSION.SDK_INT >= 30 &&
            decoder.codecInfo.getCapabilitiesForType(mime).isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
        ) media.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        decoder.setCallback(this, queue)
        decoder.configure(media, surface, null, 0)
        decoder.start()
        queue.postDelayed(stalled, DECODES_WITHIN)
    }

    private fun feed() {
        val decoder = codec ?: return
        while (available.isNotEmpty() && waiting.isNotEmpty()) {
            val index = available.removeFirst()
            val unit = waiting.removeFirst()
            room.release()
            val input = checkNotNull(decoder.getInputBuffer(index))
            unit.writeTo(input)
            val flags = if (unit.whole) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            decoder.queueInputBuffer(index, 0, input.position(), System.nanoTime() / 1000, flags)
        }
    }

    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
        if (codec != this.codec) return
        decoding {
            available.addLast(index)
            feed()
        }
    }

    override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
        if (codec != this.codec) return
        decoding {
            queue.removeCallbacks(stalled)
            val current = checkNotNull(format)
            codec.releaseOutputBuffer(index, true)
            ui.post { if (!stopped) show(null, current.width, current.height) }
        }
    }

    override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit

    override fun onError(codec: MediaCodec, error: MediaCodec.CodecException) {
        if (codec == this.codec) failed()
    }

    private inline fun decoding(block: () -> Unit) {
        if (stopped) return
        try {
            block()
        } catch (_: Exception) {
            failed()
        }
    }

    private fun failed() {
        if (stopped) return
        stopped = true
        room.release(WAITING)
        ui.post(fallback)
    }

    private fun reset() {
        queue.removeCallbacks(stalled)
        codec?.release()
        codec = null
        format = null
        room.release(waiting.size)
        waiting.clear()
        available.clear()
    }

    fun close() {
        stopped = true
        room.release(WAITING)
        queue.post {
            try {
                reset()
            } finally {
                surface.release()
                thread.quit()
            }
        }
    }
}
