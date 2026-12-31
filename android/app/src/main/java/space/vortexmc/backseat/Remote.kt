package space.vortexmc.backseat

import android.content.Context
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import org.json.JSONObject
import space.vortexmc.remote.Events
import space.vortexmc.remote.KIND_JSON
import space.vortexmc.remote.Relay
import space.vortexmc.remote.Session
import space.vortexmc.remote.State

/**
 * The one link to the laptop, kept outside the window so the microphone goes on when the window
 * is not in front. Everything here runs on the main thread, except the video.
 */
object Remote {
    interface Screen {
        fun tell(call: String, value: Any?)
        fun picture(): Picture
    }

    private val main = Handler(Looper.getMainLooper())
    private var session: Session? = null
    /** Raised for every new link, so that a closed one can't speak any more. */
    private var generation = 0
    private var ready = false
    private var everReady = false
    /** Connected through the relay, from away from home. */
    private var away = false
    /** The laptop shows its login screen: there is no picture to ask for. */
    private var atLogin = false
    private var size: Pair<Int, Int>? = null
    private var watching = false
    var window: Screen? = null
    var micOn = false
        private set
    /** Whether the speaker in use is this phone's and not the laptop's. */
    @Volatile var speakerHere = false
        private set
    private var awake: WifiManager.WifiLock? = null
    @Volatile private var player: Player? = null

    private fun setMic(on: Boolean) {
        micOn = on
        player?.call = on
        keepAwake()
    }

    private fun setSound(context: Context, on: Boolean) {
        speakerHere = on
        if (!on) {
            player?.stop()
            player = null
        } else if (player == null) {
            player = Player(context).also { it.call = micOn }
        }
        keepAwake()
        window?.tell("state", JSONObject().put("sound", on))
    }

    /** Stops Wi-Fi dozing between packets while sound crosses it, which delays them in lumps. */
    private fun keepAwake() {
        val context = app ?: return
        if (micOn || speakerHere) {
            if (awake != null) return
            awake = context.getSystemService(WifiManager::class.java)
                .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "backseat:sound")
                .apply { acquire() }
        } else {
            awake?.release()
            awake = null
        }
    }
    /*
     * The lock lives here and not in the window: the link can outlive the window. Nothing
     * connects, shows, types or listens while locked.
     */
    private const val AWAY_LIMIT_MS = 5 * 60_000L
    private var unlocked = false
    /** When the window was left, or 0 while it is in front. */
    @Volatile private var leftAt = 0L
    private var app: Context? = null
    private val lockLater = Runnable { app?.let(::lock) }

    /** After five minutes away the app locks: nothing stays connected, the microphone included. */
    fun awayTooLong() = leftAt != 0L && SystemClock.elapsedRealtime() - leftAt > AWAY_LIMIT_MS

    val locked get() = !unlocked || awayTooLong()

    /** The fingerprint was good. */
    fun unlock() {
        unlocked = true
    }

    fun lock(context: Context) {
        unlocked = false
        close(context)
    }

    /** The window went out of sight. The link stays only for a mic that may stay on. */
    fun left(context: Context, mayKeepMic: Boolean) {
        app = context.applicationContext
        leftAt = SystemClock.elapsedRealtime()
        // Nothing stays held down on the laptop while nobody is looking.
        send("""{"t":"modifiers","mods":0}""")
        watch(false)
        if (!mayKeepMic || !micOn) close(context)
        main.removeCallbacks(lockLater)
        main.postDelayed(lockLater, AWAY_LIMIT_MS)
    }

    fun returned(context: Context) {
        main.removeCallbacks(lockLater)
        if (awayTooLong()) lock(context)
        leftAt = 0
    }

    /** The mic was turned off or failed. Out of sight there is then nothing to stay connected for. */
    fun micEnded(context: Context) {
        stopMic(context)
        if (leftAt != 0L) close(context)
    }

    val connected get() = session != null

    fun connect(context: Context) {
        if (session != null || locked) return
        app = context.applicationContext
        val laptop = Laptop(context.applicationContext)
        val mine = ++generation
        everReady = false
        state("join")
        session = laptop.session(Build.MODEL, object : Events {
            private fun on(what: () -> Unit) {
                main.post { if (mine == generation) what() }
            }

            override fun state(state: State) = on {
                when (state) {
                    is State.Ready -> {
                        if (laptop.waiting) window?.tell("tip", "Paired with ${state.laptopName}")
                        laptop.accepted()
                        ready = true
                        atLogin = false
                        if (!everReady) window?.tell("name", state.laptopName)
                        everReady = true
                        away = state.away
                        state("on")
                        screen()
                    }
                    State.Lost -> {
                        ready = false
                        atLogin = false
                        window?.picture()?.stop()
                        if (everReady) {
                            state("lost")
                            stopMic(context)
                        } else {
                            close(context)
                            if (laptop.waiting) {
                                // Never accepted, so the code is no use later: offer the scanner again.
                                laptop.forget()
                                state("unpaired", "Can’t reach your laptop. Make a new code on it and pair again")
                            } else {
                                // With a relay, being somewhere else is no reason to fail.
                                val where = if (laptop.relay == null) "on this Wi-Fi" else "online"
                                state("off", "Can’t reach your laptop. Is it awake and $where?")
                            }
                        }
                    }
                    is State.Refused -> {
                        close(context)
                        if (state.reason == "not_paired") {
                            laptop.forget()
                            state("unpaired", "The laptop doesn’t know this phone. Pair again")
                        } else {
                            state("off", "The laptop and this app are different versions")
                        }
                    }
                    State.Connecting -> Unit
                }
            }

            override fun relay(relay: Relay?) = on { laptop.relay = relay }
            override fun loginScreen() = on {
                atLogin = true
                window?.picture()?.stop()
                state("on")
            }

            override fun unlocked(problem: String?) = on {
                window?.tell("unlocked", JSONObject().put("problem", problem ?: JSONObject.NULL))
            }
            override fun delay(milliseconds: Long) = on { window?.tell("delay", milliseconds) }
            override fun clipboard(text: String) = on { window?.tell("clip", text) }
            override fun window(x: Double, y: Double, width: Double, height: Double) = on {
                window?.tell("window", JSONObject().put("x", x).put("y", y).put("width", width).put("height", height))
            }

            override fun screenSize(width: Int, height: Int) = on {
                size = width to height
                window?.picture()?.size(width, height)
                state("on")
            }

            override fun video(key: Boolean, data: ByteArray, offset: Int) {
                if (mine == generation) window?.picture()?.video(key, data, offset)
            }

            override fun screenStopped() = on {
                window?.picture()?.stop()
                main.postDelayed({ if (mine == generation && ready) screen() }, 1_000)
            }

            override fun mic(on: Boolean) = on {
                setMic(on)
                window?.tell("state", JSONObject().put("mic", on))
                if (!on) micEnded(context.applicationContext)
            }

            override fun sound(on: Boolean) = on { setSound(context.applicationContext, on) }

            override fun heard(samples: ByteArray) {
                if (mine == generation) player?.push(samples)
            }

            override fun soundFailed() = on {
                window?.tell("tip", "No sound from the laptop. Update Backseat on it and try again")
            }
        })
        if (session == null) state("unpaired")
    }

    private fun state(link: String, why: String? = null) {
        window?.tell("state", JSONObject().put("link", link).put("why", why).put("mic", micOn).put("sound", speakerHere).put("away", away).put("login", atLogin).apply {
            size?.let { put("width", it.first).put("height", it.second) }
        })
    }

    /** The picture is only asked for while there is somewhere to show it. */
    fun watch(on: Boolean) {
        watching = on
        screen()
    }

    fun screen() {
        val current = session ?: return
        if (ready && watching && !atLogin && !locked && window?.picture()?.ready == true) current.startScreen()
        else if (!watching) {
            current.stopScreen()
            window?.picture()?.stop()
        }
    }

    fun send(json: String) {
        if (locked) return
        session?.send { link -> link.send(KIND_JSON, json.toByteArray()) }
    }

    fun startMic() {
        if (!locked) session?.startMic()
    }

    fun sound(samples: ByteArray) = session?.sound(samples)

    /** The laptop's sound on this phone, on or off. */
    fun speaker(context: Context, on: Boolean) {
        if (on) {
            if (!locked) session?.startSound()
        } else {
            session?.stopSound()
            setSound(context.applicationContext, false)
        }
    }

    fun stopMic(context: Context) {
        setMic(false)
        session?.stopMic()
        MicService.stop(context.applicationContext)
        window?.tell("state", JSONObject().put("mic", false))
    }

    fun close(context: Context) {
        generation++
        ready = false
        atLogin = false
        val open = session != null
        stopMic(context)
        speaker(context, false)
        if (open) state("off")
        session?.close()
        session = null
        window?.picture()?.stop()
    }
}
