package tools.meh.phone

import android.content.ClipboardManager
import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject

internal class Keys(context: Context, private val send: (JSONObject) -> Unit) : View(context) {
    var typing by mutableStateOf(false)
        private set

    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
        isFocusableInTouchMode = true
        setOnFocusChangeListener { _, focused -> typing = focused }
    }

    fun show(open: Boolean) {
        val manager = context.getSystemService(InputMethodManager::class.java)
        if (open) {
            if (requestFocus()) manager?.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
        } else if (hasFocus()) {
            manager?.hideSoftInputFromWindow(windowToken, 0)
            clearFocus()
        }
    }

    private fun press(key: String, event: KeyEvent? = null) {
        val held = json(
            "alt" to (event?.isAltPressed == true), "ctrl" to (event?.isCtrlPressed == true),
            "meta" to (event?.isMetaPressed == true), "shift" to (event?.isShiftPressed == true)
        )
        val input = json("do" to "key", "key" to key, "held" to held)
        if (key == "Enter") input.put("text", "\r")
        send(input)
    }

    private fun text(value: String) {
        when (value) {
            "" -> Unit
            "\n", "\r" -> press("Enter")
            "\t" -> press("Tab")
            else -> send(json("do" to "text", "text" to value))
        }
    }

    private fun paste() {
        val clipboard = context.getSystemService(ClipboardManager::class.java)
        clipboard?.primaryClip?.getItemAt(0)?.text?.let { text(it.toString()) }
    }

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or
            InputType.TYPE_TEXT_FLAG_MULTI_LINE
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or
            EditorInfo.IME_ACTION_NONE
        return object : BaseInputConnection(this, true) {
            override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
                editable?.clear()
                this@Keys.text(text?.toString().orEmpty())
                return true
            }

            override fun finishComposingText(): Boolean {
                editable?.let {
                    text(it.toString())
                    it.clear()
                }
                return super.finishComposingText()
            }

            override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
                if (!editable.isNullOrEmpty()) return super.deleteSurroundingText(beforeLength, afterLength)
                repeat(beforeLength.coerceIn(0, 100)) { press("Backspace") }
                repeat(afterLength.coerceIn(0, 100)) { press("Delete") }
                return true
            }

            override fun deleteSurroundingTextInCodePoints(beforeLength: Int, afterLength: Int) =
                deleteSurroundingText(beforeLength, afterLength)

            override fun performEditorAction(actionCode: Int): Boolean {
                press("Enter")
                return true
            }

            override fun performContextMenuAction(id: Int): Boolean {
                when (id) {
                    android.R.id.copy -> send(json("do" to "copy"))
                    android.R.id.cut -> send(json("do" to "copy", "cut" to true))
                    android.R.id.paste -> paste()
                    else -> return super.performContextMenuAction(id)
                }
                return true
            }
        }
    }

    override fun onKeyPreIme(keyCode: Int, event: KeyEvent): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK && event.action == KeyEvent.ACTION_UP) show(false)
        return super.onKeyPreIme(keyCode, event)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        val command = event.isMetaPressed || event.isCtrlPressed
        val key = when (keyCode) {
            KeyEvent.KEYCODE_DEL -> "Backspace"
            KeyEvent.KEYCODE_FORWARD_DEL -> "Delete"
            KeyEvent.KEYCODE_TAB -> "Tab"
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> "Enter"
            KeyEvent.KEYCODE_ESCAPE -> "Escape"
            KeyEvent.KEYCODE_MOVE_HOME -> "Home"
            KeyEvent.KEYCODE_MOVE_END -> "End"
            KeyEvent.KEYCODE_PAGE_UP -> "PageUp"
            KeyEvent.KEYCODE_PAGE_DOWN -> "PageDown"
            KeyEvent.KEYCODE_DPAD_UP -> "ArrowUp"
            KeyEvent.KEYCODE_DPAD_DOWN -> "ArrowDown"
            KeyEvent.KEYCODE_DPAD_LEFT -> "ArrowLeft"
            KeyEvent.KEYCODE_DPAD_RIGHT -> "ArrowRight"
            else -> null
        }
        when {
            key != null -> press(key, event)
            command && keyCode == KeyEvent.KEYCODE_V -> paste()
            command && keyCode == KeyEvent.KEYCODE_C -> send(json("do" to "copy"))
            command && keyCode == KeyEvent.KEYCODE_X -> send(json("do" to "copy", "cut" to true))
            command && keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z ->
                press(('a' + (keyCode - KeyEvent.KEYCODE_A)).toString(), event)
            event.unicodeChar > 0 -> text(String(Character.toChars(event.unicodeChar)))
            else -> return super.onKeyDown(keyCode, event)
        }
        return true
    }
}
