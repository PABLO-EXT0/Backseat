package space.vortexmc.backseat

import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.webkit.WebView

/**
 * The window's web view. While [toLaptop] is set, the phone's keyboard does not type into the
 * page: every character goes to [typed] and every special key to [pressed].
 */
class Page(context: Context, private val typed: (String) -> Unit, private val pressed: (String) -> Unit) : WebView(context) {
    private var toLaptop = false

    fun keyboard(open: Boolean) {
        val manager = context.getSystemService(InputMethodManager::class.java)
        toLaptop = open
        if (open) {
            requestFocus()
            manager.restartInput(this)
            manager.showSoftInput(this, 0)
            // The web view closes a keyboard it did not ask for as the page redraws, so ask again after.
            for (wait in longArrayOf(150, 450)) postDelayed({ if (toLaptop) manager.showSoftInput(this, 0) }, wait)
        } else {
            manager.restartInput(this)
            manager.hideSoftInputFromWindow(windowToken, 0)
        }
    }

    /** The page's own text box takes the keyboard for a while, then gives it back. */
    fun box(open: Boolean) {
        val manager = context.getSystemService(InputMethodManager::class.java)
        toLaptop = !open
        requestFocus()
        manager.restartInput(this)
        postDelayed({ manager.showSoftInput(this, 0) }, 120)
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
    override fun dispatchKeyEvent(event: KeyEvent) = (toLaptop && special(event)) || super.dispatchKeyEvent(event)

    override fun onCheckIsTextEditor() = toLaptop || super.onCheckIsTextEditor()

    override fun onCreateInputConnection(info: EditorInfo): InputConnection? {
        if (!toLaptop) return super.onCreateInputConnection(info)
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
