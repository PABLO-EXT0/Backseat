package space.vortexmc.remote

import org.junit.jupiter.api.Timeout
import java.io.File
import java.util.concurrent.TimeUnit
import java.security.KeyStore
import javax.net.ssl.KeyManager
import javax.net.ssl.KeyManagerFactory
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNull
import kotlin.test.assertTrue

private fun phoneKeys(): Array<KeyManager> {
    val file = File.createTempFile("phone", ".p12").apply { delete(); deleteOnExit() }
    val password = "throwaway"
    val made = ProcessBuilder(
        System.getProperty("java.home") + "/bin/keytool", "-genkeypair", "-keyalg", "EC",
        "-groupname", "secp256r1", "-dname", "CN=phone", "-alias", "phone", "-keystore", file.path,
        "-storetype", "PKCS12", "-storepass", password,
    ).redirectErrorStream(true).start()
    check(made.waitFor() == 0) { made.inputStream.bufferedReader().readText() }
    val store = KeyStore.getInstance("PKCS12").apply { file.inputStream().use { load(it, password.toCharArray()) } }
    return KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
        .apply { init(store, password.toCharArray()) }.keyManagers
}

class LinkTest {
    @Test
    fun readsTheQrText() {
        val fp = "ab".repeat(32)
        val code = "A".repeat(22)
        val link = PairingLink.parse("phoneremote://pair?v=1&fp=$fp&code=$code&at=192.168.1.5:47800")!!
        assertEquals(listOf("192.168.1.5" to 47800), link.addresses)
        assertNull(PairingLink.parse("phoneremote://pair?v=1&fp=short&code=$code"))
        assertNull(PairingLink.parse("https://example.com"))
    }

    /** Against a running laptop side; see tools/e2e.sh. */
    @Test
    @Timeout(90, unit = TimeUnit.SECONDS, threadMode = Timeout.ThreadMode.SEPARATE_THREAD)
    fun drivesTheRealLaptopSide() {
        val link = PairingLink.parse(System.getenv("PHONE_REMOTE_LINK").orEmpty()) ?: return println("no laptop side given")
        val (host, port) = link.addresses.first()
        val keys = phoneKeys()
        fun open(role: Role, code: String? = null) =
            Link.open(Link.connect(host, port), link.fingerprint, keys, role, "test phone", code)

        assertEquals("not_paired", assertFailsWith<Refused> { open(Role.CONTROL) }.reason)

        val control = open(Role.CONTROL, link.code)
        fun expect(type: String): org.json.JSONObject {
            while (true) {
                val message = control.receive().message()
                if (message.getString("t") == type) return message
            }
        }

        open(Role.SCREEN).use { screen ->
            val size = screen.receive().message()
            println("screen ${size.getInt("width")}x${size.getInt("height")}")
            val first = screen.receive()
            assertEquals(KIND_VIDEO, first.kind)
            assertEquals(1, first.body[0].toInt(), "the first frame is a key frame")
            val video = File("build/screen.h264").outputStream()
            video.write(first.body, 1, first.body.size - 1)
            // Typing changes the screen, which makes more frames.
            control.point(0.5, 0.5)
            control.click()
            control.text("Hello, World! é 漢 \"quoted\" ~|")
            control.key("enter")
            control.text("second line")
            // Shortcuts the desktop listens for: Super+K, and Super held while scrolling.
            control.key("k", 8)
            control.modifiers(8)
            control.scroll(0.0, 1.0)
            control.modifiers(0)
            var frames = 0
            screen.receiveTimeoutMillis = 1500
            try {
                while (true) {
                    val frame = screen.receive()
                    video.write(frame.body, 1, frame.body.size - 1)
                    frames++
                }
            } catch (quiet: java.net.SocketTimeoutException) {
                println("$frames frames after typing")
            }
            assertTrue(frames > 0)
            video.close()
        }

        control.clipboard("copied on the phone ✓")
        control.windowAt()
        assertEquals(0.0, expect("window").getDouble("width"), "not Hyprland here")
        control.ping(1)
        expect("pong")
        Thread.sleep(500)
        assertEquals("copied on the phone ✓", sh("wl-paste -n"))
        sh("wl-copy 'copied on the laptop' >/dev/null 2>&1")
        assertEquals("copied on the laptop", expect("clipboard").getString("text"))

        open(Role.MIC).use { mic ->
            // Two seconds of a 440 Hz tone, recorded from the default microphone.
            val recorder = ProcessBuilder("sh", "-c", "sleep 0.5; timeout -s INT 1 parecord --latency-msec=20 --raw --rate=48000 --channels=1 --format=s16le build/mic.raw")
                .inheritIO().start()
            val chunk = ByteArray(960)
            val start = System.nanoTime()
            for (i in 0 until 200) {
                for (n in 0 until 480) {
                    val v = (Math.sin(2 * Math.PI * 440 * (i * 480 + n) / 48000.0) * 12000).toInt()
                    chunk[n * 2] = v.toByte()
                    chunk[n * 2 + 1] = (v shr 8).toByte()
                }
                mic.sound(chunk)
                val wait = start + (i + 1) * 10_000_000L - System.nanoTime()
                if (wait > 0) Thread.sleep(wait / 1_000_000, (wait % 1_000_000).toInt())
                if (i == 100) println("default source while on: " + sh("pw-metadata 0 default.audio.source"))
            }
            recorder.waitFor()
            val heard = File("build/mic.raw").readBytes()
            val loudest = (0 until heard.size / 2).maxOfOrNull { Math.abs(((heard[it * 2 + 1].toInt() shl 8) or (heard[it * 2].toInt() and 255))) } ?: 0
            println("recorded ${heard.size} bytes, loudest sample $loudest")
            assertTrue(loudest > 6000, "the phone was not heard")
        }
        open(Role.SOUND).use { speaker ->
            // A tone played on the laptop's default output must arrive here.
            Thread.sleep(500)
            println("default sink while on: " + sh("pw-metadata 0 default.audio.sink"))
            val player = ProcessBuilder("sh", "-c", "python3 -c 'import math,struct,sys; sys.stdout.buffer.write(b\"\".join(struct.pack(\"<h\",int(12000*math.sin(2*math.pi*440*i/48000)))*2 for i in range(96000)))' | pacat --raw --rate=48000 --channels=2 --format=s16le")
                .inheritIO().start()
            var loudest = 0
            var bytes = 0
            var id = 100L
            val end = System.nanoTime() + 3_000_000_000L
            speaker.receiveTimeoutMillis = 3000
            speaker.ping(++id)
            while (System.nanoTime() < end) {
                val frame = speaker.receive()
                if (frame.kind != KIND_AUDIO) { speaker.ping(++id); continue }
                bytes += frame.body.size
                for (i in 0 until frame.body.size / 2) {
                    loudest = maxOf(loudest, Math.abs(((frame.body[i * 2 + 1].toInt() shl 8) or (frame.body[i * 2].toInt() and 255))))
                }
            }
            player.waitFor()
            println("laptop sound: $bytes bytes, loudest sample $loudest")
            assertTrue(loudest > 6000, "the laptop was not heard")
        }
        Thread.sleep(500)
        println("default sink after: " + sh("pw-metadata 0 default.configured.audio.sink"))

        Thread.sleep(500)
        println("default source after: " + sh("pw-metadata 0 default.configured.audio.source"))
        control.close()

        // The same phone through the class the app uses.
        val ready = java.util.concurrent.CountDownLatch(1)
        val delayed = java.util.concurrent.CountDownLatch(1)
        val pictured = java.util.concurrent.CountDownLatch(1)
        val heard = java.util.concurrent.CountDownLatch(1)
        val micStates = java.util.Collections.synchronizedList(mutableListOf<Boolean>())
        val stopped = java.util.concurrent.atomic.AtomicInteger()
        val events = object : Events {
            override fun state(state: State) {
                if (state is State.Ready) ready.countDown()
            }
            override fun delay(milliseconds: Long) = delayed.countDown()
            override fun video(key: Boolean, data: ByteArray, offset: Int) = pictured.countDown()
            override fun mic(on: Boolean) {
                micStates.add(on)
                if (on) heard.countDown()
            }
            override fun screenStopped() {
                stopped.incrementAndGet()
            }
        }
        Session({ Link.connect(host, port) }, link.fingerprint, keys, "test phone", null, events).use {
            assertTrue(ready.await(5, TimeUnit.SECONDS), "never ready")
            assertTrue(delayed.await(5, TimeUnit.SECONDS), "no pong")
            it.send { control -> control.key("escape") }
            it.startScreen()
            assertTrue(pictured.await(5, TimeUnit.SECONDS), "no picture")
            it.startMic()
            assertTrue(heard.await(5, TimeUnit.SECONDS), "mic did not start")
            it.sound(ByteArray(960))
            // Off and on again at once: the last word must be "on", and stay so.
            it.stopMic()
            it.startMic()
            repeat(30) { _ ->
                Thread.sleep(100)
                it.sound(ByteArray(960))
            }
            assertEquals(true, micStates.last(), "$micStates")
            // A screen where nothing moves stays connected past the silence limit.
            Thread.sleep(12_000)
            assertEquals(0, stopped.get(), "the still picture was dropped")
        }
    }

    private fun sh(command: String): String =
        ProcessBuilder("sh", "-c", command).redirectError(ProcessBuilder.Redirect.INHERIT).start()
            .inputStream.bufferedReader().readText()
}
