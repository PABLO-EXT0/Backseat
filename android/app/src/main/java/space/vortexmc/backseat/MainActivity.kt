package space.vortexmc.backseat

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.NotificationManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.ClipDescription
import android.os.PersistableBundle
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.graphics.Color
import android.hardware.biometrics.BiometricManager.Authenticators
import android.hardware.biometrics.BiometricPrompt
import android.os.Bundle
import android.os.CancellationSignal
import android.os.VibrationEffect
import android.os.Vibrator
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.window.OnBackInvokedDispatcher
import com.google.zxing.integration.android.IntentIntegrator
import org.json.JSONObject
import space.vortexmc.remote.PairingLink
import java.io.ByteArrayInputStream

/**
 * The window: the laptop's picture, and over it the page from assets/ui with the scene and the
 * controls. The window is padded for the system bars and never for the keyboard.
 */
class MainActivity : Activity(), Remote.Screen {
    private lateinit var laptop: Laptop
    private lateinit var picture: Picture
    private lateinit var page: Page
    private var ready = false
    private var keyboardHeight = 0
    private var resumed = false
    /** The fingerprint prompt is up. */
    private var asking = false
    /** The window has just come up or back, so the prompt opens without a tap, once. */
    private var mayAsk = true

    private val noKeyboard = Runnable { tell("ime", 0) }

    override fun picture() = picture

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        laptop = Laptop(this)
        // A new window starts locked, whatever is still connected from the last one.
        Remote.lock(this)
        // The end-to-end test drives the debug app's page.
        WebView.setWebContentsDebuggingEnabled(applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0)
        // The laptop's screen stays out of screenshots and the recent apps list.
        if (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE == 0) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        picture = Picture(this) { Remote.screen() }
        val keys = Keys(this, { tell("typed", it) }, { tell("press", it) })
        page = Page(this, keys)
        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.rgb(0x17, 0x18, 0x1b))
            // One pixel, under everything: a view with no size can't hold the keyboard.
            addView(keys, FrameLayout.LayoutParams(1, 1))
            addView(picture)
            addView(page)
        }
        window.setDecorFitsSystemWindows(false)
        // The keyboard's height goes to the page; the window itself stays as it is.
        root.setOnApplyWindowInsetsListener { view, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            val height = (insets.getInsets(WindowInsets.Type.ime()).bottom - bars.bottom).coerceAtLeast(0)
            if (height != keyboardHeight) {
                keyboardHeight = height
                page.removeCallbacks(noKeyboard)
                // Keyboards vanish for a moment when they switch fields.
                if (height == 0) page.postDelayed(noKeyboard, 350)
                else tell("ime", height / resources.displayMetrics.density)
            }
            WindowInsets.CONSUMED
        }
        setContentView(root)
        setUp(page)
        onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT) {
            page.evaluateJavascript("window.BS.back()") { if (it != "true") moveTaskToBack(true) }
        }
        Remote.window = this
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun setUp(view: WebView) {
        view.setBackgroundColor(Color.TRANSPARENT)
        view.settings.javaScriptEnabled = true
        view.settings.allowContentAccess = false
        view.settings.allowFileAccess = false
        view.settings.textZoom = 100
        view.settings.setSupportZoom(false)
        view.overScrollMode = WebView.OVER_SCROLL_NEVER
        view.isVerticalScrollBarEnabled = false
        view.isHorizontalScrollBarEnabled = false
        view.addJavascriptInterface(Bridge(), "Native")
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest) = true

            // Only the page from the APK can be loaded.
            override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest): WebResourceResponse {
                val path = request.url.path.orEmpty().removePrefix("/")
                val type = when (path.substringAfterLast('.')) {
                    "html" -> "text/html"
                    "js" -> "text/javascript"
                    "css" -> "text/css"
                    "woff2" -> "font/woff2"
                    else -> "application/octet-stream"
                }
                val body = if (request.url.host == HOST) runCatching { assets.open("ui/$path") }.getOrNull() else null
                return body?.let { WebResourceResponse(type, "utf-8", it) }
                    ?: WebResourceResponse("text/plain", "utf-8", 404, "Not found", emptyMap(), ByteArrayInputStream(ByteArray(0)))
            }
        }
        view.loadUrl("https://$HOST/index.html")
    }

    override fun tell(call: String, value: Any?) {
        if (!ready) return
        val argument = when (value) {
            null -> ""
            is String -> JSONObject.quote(value)
            else -> value.toString()
        }
        page.evaluateJavascript("window.BS.$call($argument)", null)
    }

    override fun onStart() {
        super.onStart()
        Remote.window = this
        Remote.returned(this)
        Remote.connect(this) // Does nothing while locked.
        Remote.watch(true)
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        askUnasked()
    }

    override fun onPause() {
        super.onPause()
        resumed = false
    }

    private fun askUnasked() {
        if (!ready || !resumed || !mayAsk || !laptop.paired || !Remote.locked) return
        mayAsk = false
        unlock()
    }

    override fun onStop() {
        super.onStop()
        // The screen lock's own page stops this window too; that is not leaving.
        if (!asking) mayAsk = true
        tell("release", null)
        // A mic with no notification would listen out of sight with no way to see or stop it.
        Remote.left(this, mayKeepMic = notificationShows())
    }

    override fun onDestroy() {
        if (Remote.window === this) Remote.window = null
        if (isFinishing && !Remote.micOn) Remote.close(this)
        page.destroy()
        super.onDestroy()
    }

    private fun notificationShows(): Boolean {
        val manager = getSystemService(NotificationManager::class.java)
        return manager.areNotificationsEnabled() &&
            manager.getNotificationChannel("mic")?.importance != NotificationManager.IMPORTANCE_NONE
    }

    private fun unlock() {
        if (!laptop.paired) {
            tell("state", JSONObject().put("link", "unpaired"))
            return
        }
        if (!Remote.locked) {
            Remote.connect(this)
            return
        }
        if (asking) return
        asking = true
        BiometricPrompt.Builder(this)
            .setTitle("Open your laptop")
            .setAllowedAuthenticators(Authenticators.BIOMETRIC_STRONG or Authenticators.DEVICE_CREDENTIAL)
            .build()
            .authenticate(CancellationSignal(), mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    asking = false
                    Remote.unlock()
                    Remote.connect(this@MainActivity)
                }

                override fun onAuthenticationError(code: Int, message: CharSequence) {
                    asking = false
                    // A phone with no screen lock has nothing to ask for.
                    if (code == BiometricPrompt.BIOMETRIC_ERROR_NO_DEVICE_CREDENTIAL) {
                        tell("tip", "Set a screen lock on your phone first")
                    }
                }
            })
    }

    private fun mic(on: Boolean) {
        if (!on) return Remote.stopMic(this)
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            MicService.start(this)
        } else {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO, Manifest.permission.POST_NOTIFICATIONS), MIC)
        }
    }

    override fun onRequestPermissionsResult(code: Int, permissions: Array<String>, results: IntArray) {
        if (code != MIC) return super.onRequestPermissionsResult(code, permissions, results)
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) MicService.start(this)
        else tell("tip", "Backseat needs the microphone for this. Allow it in the phone’s settings")
    }

    private fun full(on: Boolean) {
        requestedOrientation = if (on) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        val bars = window.insetsController ?: return
        if (on) {
            bars.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            bars.hide(WindowInsets.Type.systemBars())
        } else {
            bars.show(WindowInsets.Type.systemBars())
        }
    }

    private fun pair(text: String) {
        val link = PairingLink.parse(text.trim())
        if (link == null) {
            tell("tip", "That isn’t a Backseat pairing link")
            return
        }
        Remote.close(this)
        laptop.pair(link)
        tell("state", JSONObject().put("link", "off").put("why", "Code read. Tap to take off"))
        mayAsk = true
        askUnasked()
    }

    // Only a code scanned or pasted here pairs: a link from another app is never taken.
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        val scanned = IntentIntegrator.parseActivityResult(request, result, data)?.contents
        if (scanned != null) pair(scanned) else super.onActivityResult(request, result, data)
    }

    /** What the page may ask for. It is our own page, and calls arrive off the main thread. */
    private inner class Bridge {
        private fun main(what: () -> Unit) = runOnUiThread(what)

        @JavascriptInterface
        fun ready() = main {
            ready = true
            val link = if (laptop.paired) "off" else "unpaired"
            tell("state", JSONObject().put("link", link))
            askUnasked()
        }

        @JavascriptInterface
        fun unlock() = main { this@MainActivity.unlock() }

        @JavascriptInterface
        fun close() = main {
            Remote.close(this@MainActivity)
            tell("state", JSONObject().put("link", "off"))
        }

        @JavascriptInterface
        fun send(json: String) = main { Remote.send(json) }

        @JavascriptInterface
        fun picture(x: Float, y: Float, w: Float, h: Float, sx: Float, sy: Float, sw: Float, sh: Float) = main {
            val d = resources.displayMetrics.density
            picture.show(floatArrayOf(x * d, y * d, w * d, h * d, sx, sy, sw, sh))
            if (w > 0) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }

        @JavascriptInterface
        fun mic(on: Boolean) = main { this@MainActivity.mic(on) }

        @JavascriptInterface
        fun sound(on: Boolean) = main { Remote.speaker(this@MainActivity, on) }

        @JavascriptInterface
        fun full(on: Boolean) = main { this@MainActivity.full(on) }

        @JavascriptInterface
        fun keyboard(open: Boolean) = main { page.keyboard(open) }

        @JavascriptInterface
        fun box(open: Boolean) = main { page.box(open) }

        @JavascriptInterface
        fun clipboardRead(): String {
            val clip = getSystemService(ClipboardManager::class.java).primaryClip ?: return ""
            return clip.getItemAt(0)?.coerceToText(this@MainActivity)?.toString().orEmpty().take(16_000)
        }

        @JavascriptInterface
        fun clipboardWrite(text: String) = main {
            val clip = ClipData.newPlainText("From your laptop", text)
            clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
            getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        }

        @JavascriptInterface
        fun buzz(milliseconds: Int) {
            getSystemService(Vibrator::class.java).vibrate(
                VibrationEffect.createOneShot(milliseconds.coerceIn(1, 100).toLong(), VibrationEffect.DEFAULT_AMPLITUDE),
            )
        }

        @JavascriptInterface
        fun scan() = main {
            IntentIntegrator(this@MainActivity)
                .setDesiredBarcodeFormats(IntentIntegrator.QR_CODE)
                .setPrompt("Point at the code on your laptop")
                .setBeepEnabled(false)
                .setOrientationLocked(false)
                .initiateScan()
        }

        @JavascriptInterface
        fun pairText(text: String) = main { pair(text) }
    }

    private companion object {
        const val HOST = "backseat.invalid"
        const val MIC = 1
    }
}
