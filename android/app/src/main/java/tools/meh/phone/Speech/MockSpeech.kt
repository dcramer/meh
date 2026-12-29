package tools.meh.phone

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import kotlin.math.abs
import kotlin.math.sin
import kotlinx.coroutines.*
import org.json.JSONObject

class PretendTalk(says: String, private val scope: CoroutineScope, private val hear: (JSONObject) -> Unit) {
    private val words = says.split(' ').filter { it.isNotEmpty() }
    private var beats by mutableIntStateOf(0)
    private val said get() = beats.coerceAtMost(words.size)
    val isHeard get() = beats >= words.size + 23
    private val soFar get() = words.take(said).joinToString(" ")
    private val speaking = scope.launch {
        while (true) {
            delay(120)
            hear(json("level" to if (words.isEmpty()) 0.0 else 0.2 + 0.7 * abs(sin(beats * 2.3))))
            if (++beats <= words.size) hear(json("so_far" to soFar))
        }
    }

    fun end() {
        speaking.cancel()
        scope.launch {
            delay(500)
            hear(json("text" to soFar))
        }
    }

    fun throwAway() = speaking.cancel()
}
