package space.vortexmc.backseat

import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection

/**
 * A speck of a view that holds the phone's keyboard while it types to the laptop: every character
 * goes to [typed] and every special key to [pressed].
 */
class Keys(context: Context, private val typed: (String) -> Unit, private val pressed: (String) -> Unit) : View(context) {
    init {
        // Only takes the keyboard when asked to.
        isFocusable = false
        defaultFocusHighlightEnabled = false
    }

    /** A key from the keyboard or a real one plugged into the phone. False: not one for the laptop. */
    private fun special(event: KeyEvent): Boolean {
        val name = when (event.keyCode) {
            KeyEvent.KEYCODE_DEL -> "backspace"
            KeyEvent.KEYCODE_FORWARD_DEL -> "delete"
            KeyEvent.KEYCODE_ENTER -> "enter"
            KeyEvent.KEYCODE_TAB -> "tab"
            KeyEvent.KEYCODE_ESCAPE -> "escape"
            KeyEvent.KEYCODE_DPAD_LEFT -> "left"
            KeyEvent.KEYCODE_DPAD_RIGHT -> "right"
            KeyEvent.KEYCODE_DPAD_UP -> "up"
            KeyEvent.KEYCODE_DPAD_DOWN -> "down"
            else -> null
        }
        if (name == null && event.unicodeChar == 0) return false
        if (event.action == KeyEvent.ACTION_DOWN) {
            if (name != null) pressed(name) else typed(String(Character.toChars(event.unicodeChar)))
        }
        return true
    }

    // Keys that don't come through the input connection, such as a real keyboard's.
    override fun dispatchKeyEvent(event: KeyEvent) = special(event) || super.dispatchKeyEvent(event)

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(info: EditorInfo): InputConnection {
        // A password-like field, so the keyboard doesn't correct or suggest.
        info.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN or
            EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or EditorInfo.IME_ACTION_NONE
        return object : BaseInputConnection(this, false) {
            /** What the keyboard is still putting together, already typed on the laptop. */
            private var composing = ""

            private fun replace(text: String) {
                val same = composing.commonPrefixWith(text).length
                repeat(composing.length - same) { pressed("backspace") }
                text.substring(same).split('\n').forEachIndexed { i, part ->
                    if (i > 0) pressed("enter")
                    if (part.isNotEmpty()) typed(part)
                }
            }

            override fun setComposingText(text: CharSequence, position: Int): Boolean {
                replace(text.toString())
                composing = text.toString()
                return true
            }

            override fun commitText(text: CharSequence, position: Int): Boolean {
                replace(text.toString())
                composing = ""
                return true
            }

            override fun finishComposingText(): Boolean {
                composing = ""
                return true
            }

            override fun deleteSurroundingText(before: Int, after: Int): Boolean {
                repeat(before.coerceAtMost(100)) { pressed("backspace") }
                repeat(after.coerceAtMost(100)) { pressed("delete") }
                return true
            }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                special(event)
                return true
            }

            override fun performEditorAction(action: Int): Boolean {
                pressed("enter")
                return true
            }
        }
    }
}
