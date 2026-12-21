package tools.meh.phone

object Native {
    init {
        System.loadLibrary("meh_jni")
    }

    interface Listener {
        fun hear(json: String)
        fun see(watching: Long, bytes: ByteArray, isVideo: Boolean, isWhole: Boolean, width: Int, height: Int)

        fun heard(bytes: ByteArray) = hear(bytes.decodeToString())
    }

    fun start(home: String, listener: Listener) = open(home.encodeToByteArray(), listener)
    fun ask(phone: Long, json: String) = send(phone, json.encodeToByteArray())
    fun speech(phone: Long, json: String) = dictate(phone, json.encodeToByteArray())
    fun write(json: String) = written(json.encodeToByteArray())?.decodeToString()
    fun newline(json: String) = edit(json.encodeToByteArray())?.decodeToString()
    fun listMarkers(text: String) = markers(text.encodeToByteArray())?.decodeToString()

    external fun raiseFence(phone: Long): Int
    external fun hear(phone: Long, samples: FloatArray, samplesPerSecond: Int)
    private external fun open(home: ByteArray, listener: Listener): Long
    private external fun send(phone: Long, json: ByteArray)
    private external fun dictate(phone: Long, json: ByteArray)
    private external fun written(json: ByteArray): ByteArray?
    private external fun edit(json: ByteArray): ByteArray?
    private external fun markers(text: ByteArray): ByteArray?
}
