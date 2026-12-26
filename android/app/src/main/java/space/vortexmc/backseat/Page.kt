package space.vortexmc.backseat

import android.content.Context
import android.view.View
import android.view.inputmethod.InputMethodManager
import android.webkit.WebView

/**
 * The window's web view. The phone's keyboard belongs to [keys], not to the page, except while the
 * page's own text box is in use. The web engine closes a keyboard that belongs to it whenever it
 * thinks nothing is being typed into, such as after a swipe along the bar above the keyboard.
 */
class Page(context: Context, private val keys: Keys) : WebView(context) {
    private val manager = context.getSystemService(InputMethodManager::class.java)
    /** The person has the keyboard switched on. */
    private var wanted = false

    fun keyboard(open: Boolean) {
        wanted = open
        if (open) {
            give(keys)
            // Ask again in case the window wasn't ready for the first one.
            for (wait in longArrayOf(150, 450)) postDelayed({ if (wanted && keys.isFocused) show(keys) }, wait)
        } else {
            manager.hideSoftInputFromWindow(windowToken, 0)
            isFocusable = true
            isFocusableInTouchMode = true
            requestFocus()
            keys.isFocusable = false
            manager.restartInput(this)
        }
    }

    /** The page's own text box takes the keyboard for a while, then gives it back. */
    fun box(open: Boolean) {
        if (!open) {
            // The box also lets go as the keyboard closes, and then there is nothing to hand back.
            if (wanted) give(keys)
            return
        }
        wanted = true
        isFocusable = true
        isFocusableInTouchMode = true
        requestFocus()
        keys.isFocusable = false
        manager.restartInput(this)
        postDelayed({ if (wanted && isFocused) show(this) }, 120)
    }

    /** Hands the keyboard to [to]. The page can't take it back by being touched. */
    private fun give(to: Keys) {
        to.isFocusable = true
        to.isFocusableInTouchMode = true
        to.requestFocus()
        isFocusable = false
        manager.restartInput(to)
        show(to)
    }

    private fun show(view: View) {
        manager.showSoftInput(view, 0)
    }
}
