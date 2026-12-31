package space.vortexmc.remote

import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.LinkedBlockingDeque
import java.util.concurrent.TimeUnit
import javax.net.ssl.KeyManager
import kotlin.concurrent.thread

private const val PING_EVERY_MS = 2_000L
private const val SILENT_LIMIT_MS = 10_000

/** What the app is told. Calls come on background threads. */
interface Events {
    fun state(state: State) {}
    /** The laptop said how to reach it from away, or with null that it no longer can be. */
    fun relay(relay: Relay?) {}
    /** Nobody is logged in: the laptop shows its login screen and takes only the password. */
    fun loginScreen() {}
    /** What became of the password: null when it was typed, or why it was not. */
    fun unlocked(problem: String?) {}
    /** How long the last ping took to come back. */
    fun delay(milliseconds: Long) {}
    fun clipboard(text: String) {}
    /** The window under the pointer in parts of the screen, or null. */
    fun window(x: Double, y: Double, width: Double, height: Double) {}
    fun noWindow() {}
    fun screenSize(width: Int, height: Int) {}
    /** One H.264 access unit, Annex B, in order. */
    fun video(key: Boolean, data: ByteArray, offset: Int) {}
    /** The picture stopped. Do not leave the last one looking live. */
    fun screenStopped() {}
    fun mic(on: Boolean) {}
    /** Whether the laptop's sound is coming to the phone. */
    fun sound(on: Boolean) {}
    /** A piece of it: 16-bit little-endian, stereo, 48 kHz. */
    fun heard(samples: ByteArray) {}
    /** It ended without being asked to. */
    fun soundFailed() {}
}

sealed interface State {
    data object Connecting : State
    /** [away]: through the relay and not straight over the home network. */
    data class Ready(val laptopName: String, val away: Boolean = false) : State
    /** Trying again. Anything held in the UI should be let go. */
    data object Lost : State
    /** Trying again will not help: `not_paired` or `version`. */
    data class Refused(val reason: String) : State
}

/**
 * The phone's whole side of the link. Nothing here blocks the caller.
 *
 * [reach] makes the byte streams: directly on the home network, or through a relay.
 * [code] is the pairing code from the QR, used until the laptop has accepted it.
 */
class Session(
    private val reach: Reach,
    private val fingerprint: String,
    private val keys: Array<KeyManager>,
    private val phoneName: String,
    private var code: String?,
    private val events: Events,
) : AutoCloseable {
    private val commands = LinkedBlockingDeque<(Link) -> Unit>(256)
    @Volatile private var closed = false
    @Volatile private var control: Link? = null
    /** Whether the control connection goes through the relay. The others try that way first then. */
    @Volatile private var away = false
    private var screen: Stream? = null
    private var mic: MicStream? = null
    private var speaker: Stream? = null
    private val controlThread = thread(name = "remote-control") { runControl() }

    /** The link, and whether it went through the relay. Control always tries home first. */
    private fun open(role: Role): Pair<Link, Boolean> =
        reach.open(awayFirst = role != Role.CONTROL && away) { socket ->
            // Little room for the mic to queue up in on a slow link: late sound is no use.
            if (role == Role.MIC) socket.sendBufferSize = 16 * 1024
            Link.open(socket, fingerprint, keys, role, phoneName, synchronized(this) { code })
        }

    private fun runControl() {
        var wait = 500L
        while (!closed) {
            events.state(State.Connecting)
            try {
                val (opened, relayed) = open(Role.CONTROL)
                away = relayed
                opened.use { link ->
                    synchronized(this) { code = null }
                    // What was asked for while away is stale by now.
                    commands.clear()
                    control = link
                    wait = 500L
                    events.state(State.Ready(link.laptopName, relayed))
                    serve(link)
                }
            } catch (refused: Refused) {
                events.state(State.Refused(refused.reason))
                return
            } catch (e: Exception) {
                if (closed) return
            } finally {
                control = null
            }
            // Without control the person cannot see what is on: turn it all off.
            stopMic()
            stopScreen()
            stopSound()
            events.state(State.Lost)
            try {
                Thread.sleep(wait)
            } catch (e: InterruptedException) {
                return
            }
            wait = (wait * 2).coerceAtMost(5_000)
        }
    }

    private fun serve(link: Link) {
        link.receiveTimeoutMillis = SILENT_LIMIT_MS
        val sent = HashMap<Long, Long>()
        val reader = thread(name = "remote-replies") {
            try {
                while (true) {
                    val message = link.receive().message()
                    when (message.getString("t")) {
                        "pong" -> synchronized(sent) { sent.remove(message.getLong("id")) }
                            ?.let { events.delay((System.nanoTime() - it) / 1_000_000) }
                        "relay" -> takeRelay(message)
                        "locked" -> events.loginScreen()
                        "unlocked" -> events.unlocked(message.optString("problem").ifEmpty { null })
                        "clipboard" -> events.clipboard(message.getString("text"))
                        "window" -> if (message.getDouble("width") > 0) {
                            events.window(
                                message.getDouble("x"), message.getDouble("y"),
                                message.getDouble("width"), message.getDouble("height"),
                            )
                        } else events.noWindow()
                    }
                }
            } catch (e: Exception) {
                link.close()
            }
        }
        try {
            var id = 0L
            var nextPing = System.currentTimeMillis()
            while (!closed && reader.isAlive) {
                if (System.currentTimeMillis() >= nextPing) {
                    id++
                    synchronized(sent) { sent[id] = System.nanoTime() }
                    link.ping(id)
                    nextPing = System.currentTimeMillis() + PING_EVERY_MS
                }
                commands.poll(200, TimeUnit.MILLISECONDS)?.invoke(link)
            }
        } finally {
            link.close()
            reader.join()
        }
    }

    /** With no fields there is none. Fields that make no sense change nothing. */
    private fun takeRelay(message: JSONObject) {
        val relay = if (!message.has("host")) null else {
            Relay.of(message.optString("host"), message.optInt("port"), message.optString("key")) ?: return
        }
        reach.relay = relay
        events.relay(relay)
    }

    /**
     * Runs on the sending thread, in order: `send { it.key("s", 8) }`. Dropped
     * when the laptop is not connected.
     */
    fun send(command: (Link) -> Unit) {
        val link = control ?: return
        // A full queue means the link has stalled. Dropping one command could
        // drop a release, so drop the link: the laptop then lets go of everything.
        if (!commands.offer(command)) thread { link.close() }
    }

    /** A connection besides the control one, which ends when stopped or lost. */
    private open inner class Stream(private val role: Role) {
        @Volatile var stopped = false
        @Volatile private var link: Link? = null

        fun run(body: (Link) -> Unit) = thread(name = "remote-${role.name.lowercase()}") {
            try {
                open(role).first.use {
                    link = it
                    if (!stopped) body(it)
                }
            } catch (e: IOException) {
                // Stopped by us, or lost: either way it has ended.
            } finally {
                ended()
            }
        }

        open fun ended() {}

        fun stop() {
            stopped = true
            link?.close()
        }
    }

    /** Starts the picture; call again after [Events.screenStopped] to get it back. */
    @Synchronized
    fun startScreen() {
        screen?.stop()
        val stream = object : Stream(Role.SCREEN) {
            override fun ended() {
                if (!stopped) events.screenStopped()
            }
        }
        screen = stream
        stream.run { link ->
            receiveLive(link, stream) { frame ->
                if (frame.kind == KIND_VIDEO && frame.body.isNotEmpty()) {
                    events.video(frame.body[0].toInt() == 1, frame.body, 1)
                } else if (frame.kind == KIND_JSON) {
                    val message = frame.message()
                    if (message.getString("t") == "screen") {
                        events.screenSize(message.getInt("width"), message.getInt("height"))
                    }
                }
            }
        }
    }

    /** Takes what the laptop sends on a connection where the phone only pings. */
    private fun receiveLive(link: Link, stream: Stream, take: (Frame) -> Unit) {
        // Pongs keep coming on a still screen or a quiet laptop, so silence means a dead link.
        link.receiveTimeoutMillis = SILENT_LIMIT_MS
        val pinger = thread(name = "remote-live-ping") {
            try {
                var id = 0L
                while (!stream.stopped) {
                    link.ping(++id)
                    Thread.sleep(PING_EVERY_MS)
                }
            } catch (e: Exception) {
                link.close()
            }
        }
        try {
            while (!stream.stopped) take(link.receive())
        } finally {
            pinger.interrupt()
        }
    }

    /** The laptop's sound moves to the phone until [stopSound]. */
    @Synchronized
    fun startSound() {
        speaker?.stop()
        val stream = object : Stream(Role.SOUND) {
            override fun ended() = synchronized(this@Session) {
                if (speaker === this) {
                    speaker = null
                    events.soundFailed()
                    events.sound(false)
                }
            }
        }
        speaker = stream
        stream.run { link ->
            synchronized(this) { if (speaker === stream) events.sound(true) }
            receiveLive(link, stream) { if (it.kind == KIND_AUDIO) events.heard(it.body) }
        }
    }

    @Synchronized
    fun stopSound() {
        val old = speaker ?: return
        speaker = null
        old.stop()
        events.sound(false)
    }

    @Synchronized
    fun stopScreen() {
        val old = screen ?: return
        screen = null
        old.stop()
        events.screenStopped()
    }

    private inner class MicStream : Stream(Role.MIC) {
        // About 200 ms; older sound is dropped, not queued.
        val sound = LinkedBlockingDeque<ByteArray>(20)

        // An older stream ending late must not say anything about the newer one.
        override fun ended() = synchronized(this@Session) {
            if (mic === this) {
                mic = null
                events.mic(false)
            }
        }

        fun start() = run { link ->
            synchronized(this@Session) { if (mic === this) events.mic(true) }
            while (!stopped) {
                link.sound(sound.poll(1, TimeUnit.SECONDS) ?: continue)
            }
        }
    }

    @Synchronized
    fun startMic() {
        mic?.stop()
        mic = MicStream().also { it.start() }
    }

    /** 16-bit little-endian, mono, 48 kHz, about 10 ms at a time. */
    fun sound(samples: ByteArray) {
        val queue = synchronized(this) { mic?.sound } ?: return
        while (!queue.offerLast(samples)) queue.pollFirst()
    }

    @Synchronized
    fun stopMic() {
        val old = mic ?: return
        mic = null
        old.stop()
        events.mic(false)
    }

    override fun close() {
        closed = true
        stopScreen()
        stopMic()
        stopSound()
        control?.close()
        controlThread.interrupt()
    }
}
