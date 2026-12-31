package tools.meh.phone

import android.content.Context
import org.json.JSONObject

object Native {
    init {
        System.loadLibrary("meh_jni")
    }

    interface Listener {
        fun hear(json: String)
        fun see(watching: Long, bytes: ByteArray, isVideo: Boolean, isWhole: Boolean, width: Int, height: Int)

        fun heard(bytes: ByteArray) = hear(bytes.decodeToString())
    }

    fun start(context: Context, home: String, listener: Listener) =
        open(context.applicationContext ?: context, home.encodeToByteArray(), listener)
    fun ask(phone: Long, json: String) = send(phone, json.encodeToByteArray())
    fun speech(phone: Long, json: String) = dictate(phone, json.encodeToByteArray())
    fun glass(phone: Long, json: String) = seen(phone, json.encodeToByteArray())?.decodeToString()
    fun write(phone: Long, json: String) = written(phone, json.encodeToByteArray())?.decodeToString()
    fun newline(json: String) = edit(json.encodeToByteArray())?.decodeToString()
    fun listMarkers(text: String) = markers(text.encodeToByteArray())?.decodeToString()

    fun credits(asked: JSONObject) = JSONObject(checkNotNull(credited(asked.toString().encodeToByteArray())).decodeToString())

    external fun raiseFence(phone: Long): Int
    external fun fence(phone: Long): Int
    external fun hear(phone: Long, samples: FloatArray, samplesPerSecond: Int)
    private external fun open(context: Context, home: ByteArray, listener: Listener): Long
    private external fun send(phone: Long, json: ByteArray)
    private external fun dictate(phone: Long, json: ByteArray)
    private external fun seen(phone: Long, json: ByteArray): ByteArray?
    private external fun written(phone: Long, json: ByteArray): ByteArray?
    private external fun edit(json: ByteArray): ByteArray?
    private external fun credited(json: ByteArray): ByteArray?
    private external fun markers(text: ByteArray): ByteArray?
}
