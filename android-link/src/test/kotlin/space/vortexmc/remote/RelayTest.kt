package space.vortexmc.remote

import org.json.JSONObject
import org.junit.jupiter.api.Timeout
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.security.MessageDigest
import java.util.Collections
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import javax.net.ssl.KeyManager
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocket
import javax.net.ssl.TrustManager
import javax.net.ssl.X509KeyManager
import kotlin.concurrent.thread
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotNull
import kotlin.test.assertNull

private const val KEY = "abababababababababababababababababababababababababababababababab"
private const val NONCE = "0123456789abcdef0123456789abcdef"
private const val LOCAL = "127.0.0.1"

private fun listen() = ServerSocket(0, 50, InetAddress.getByName(LOCAL))

/** Accepts on a thread until closed. */
private fun ServerSocket.serve(take: (Socket) -> Unit) = thread(isDaemon = true) {
    while (true) {
        val socket = try { accept() } catch (e: Exception) { break }
        thread(isDaemon = true) { runCatching { take(socket) } }
    }
}

/** A laptop side that welcomes anyone, tells [relayMessage] on control and answers pings. */
private class FakeLaptop(keys: Array<KeyManager>) : AutoCloseable {
    var relayMessage: JSONObject? = null
    val roles: MutableList<String> = Collections.synchronizedList(mutableListOf<String>())
    private val server = listen()
    val port = server.localPort
    val fingerprint: String
    private val context = SSLContext.getInstance("TLSv1.3")

    init {
        val manager = keys.filterIsInstance<X509KeyManager>().first()
        val certificate = manager.getCertificateChain("phone").first()
        fingerprint = MessageDigest.getInstance("SHA-256").digest(certificate.encoded).joinToString("") { "%02x".format(it) }
        context.init(keys, arrayOf<TrustManager>(), null)
        server.serve(::take)
    }

    private fun take(socket: Socket) {
        val tls = context.socketFactory.createSocket(socket, LOCAL, socket.port, true) as SSLSocket
        tls.useClientMode = false
        val input = DataInputStream(tls.inputStream)
        val output = DataOutputStream(tls.outputStream)
        fun read(): JSONObject? {
            val kind = input.readUnsignedByte()
            val body = ByteArray(input.readInt()).also(input::readFully)
            return if (kind == KIND_JSON) JSONObject(String(body)) else null
        }
        fun send(message: JSONObject) {
            val body = message.toString().toByteArray()
            output.writeByte(KIND_JSON)
            output.writeInt(body.size)
            output.write(body)
            output.flush()
        }
        val role = read()!!.getString("role")
        roles.add(role)
        send(JSONObject().put("t", "welcome").put("name", "fake laptop"))
        if (role == "control") relayMessage?.let(::send)
        if (role == "screen") send(JSONObject().put("t", "screen").put("width", 8).put("height", 6))
        while (true) {
            val message = read() ?: continue
            if (message.getString("t") == "ping") send(JSONObject().put("t", "pong").put("id", message.getLong("id")))
        }
    }

    override fun close() = server.close()
}

/** A relay that checks the phone's proof and pipes to the laptop on [laptopPort], or says away. */
private class FakeRelay(private val laptopPort: Int?) : AutoCloseable {
    private val server = listen()
    val relay = Relay(LOCAL, server.localPort, KEY)
    val lines = LinkedBlockingQueue<String>()

    init {
        server.serve(::take)
    }

    private fun take(phone: Socket) {
        val output = phone.outputStream
        output.write("BSR1 $NONCE\n".toByteArray())
        val line = StringBuilder()
        while (true) {
            val byte = phone.inputStream.read()
            if (byte < 0 || byte == '\n'.code) break
            line.append(byte.toChar())
        }
        lines.add(line.toString())
        if (line.toString() != "phone ${relay.proof(NONCE)}") return phone.close()
        if (laptopPort == null) {
            output.write("away\n".toByteArray())
            return phone.close()
        }
        val laptop = Socket(LOCAL, laptopPort)
        output.write("ok\n".toByteArray())
        thread(isDaemon = true) { pipe(phone.inputStream, laptop.outputStream); laptop.close() }
        pipe(laptop.inputStream, phone.outputStream)
        phone.close()
    }

    private fun pipe(from: InputStream, to: OutputStream) {
        runCatching {
            val buffer = ByteArray(4096)
            while (true) {
                val read = from.read(buffer)
                if (read < 0) break
                to.write(buffer, 0, read)
                to.flush()
            }
        }
    }

    override fun close() = server.close()
}

/** A port on this computer with nothing listening. */
private fun deadPort() = listen().use { it.localPort }

private class Seen : Events {
    val states = LinkedBlockingQueue<State>()
    val relays = LinkedBlockingQueue<List<Relay?>>()
    val sizes = LinkedBlockingQueue<Pair<Int, Int>>()
    override fun state(state: State) { states.add(state) }
    override fun relay(relay: Relay?) { relays.add(listOf(relay)) }
    override fun screenSize(width: Int, height: Int) { sizes.add(width to height) }
    fun ready(): State.Ready {
        while (true) {
            val state = assertNotNull(states.poll(10, TimeUnit.SECONDS), "never ready")
            if (state is State.Ready) return state
        }
    }
}

@Timeout(60, unit = TimeUnit.SECONDS, threadMode = Timeout.ThreadMode.SEPARATE_THREAD)
class RelayTest {
    private val open = mutableListOf<AutoCloseable>()
    private fun <T : AutoCloseable> T.kept() = also { open.add(it) }

    @AfterTest
    fun closeAll() = open.asReversed().forEach { it.close() }

    private val keys by lazy { phoneKeys() }
    private fun laptop() = FakeLaptop(keys).kept()
    private fun session(reach: Reach, laptop: FakeLaptop, seen: Seen) =
        Session(reach, laptop.fingerprint, keys, "test phone", null, seen).kept()

    @Test
    fun readsTheRelayFromTheQrText() {
        val start = "phoneremote://pair?v=1&fp=${"ab".repeat(32)}&code=${"A".repeat(22)}&at=$LOCAL:47810"
        assertEquals(Relay(LOCAL, 47811, KEY), PairingLink.parse("$start&relay=$LOCAL:47811&rk=$KEY")!!.relay)
        assertEquals("::1", PairingLink.parse("$start&relay=[::1]:47811&rk=$KEY")!!.relay!!.host)
        assertNull(PairingLink.parse(start)!!.relay)
        assertNull(PairingLink.parse("$start&relay=$LOCAL:47811")!!.relay)
        assertNull(PairingLink.parse("$start&relay=$LOCAL:47811&rk=short")!!.relay)
        assertNull(PairingLink.parse("$start&relay=$LOCAL&rk=$KEY")!!.relay)
    }

    @Test
    fun provesTheKeyAsTheRelayExpects() {
        // Worked out apart from this code: HMAC-SHA256(key, "phone" + nonce).
        assertEquals("7225d7d242266ef1a4fc86f745de403cffafb229270aae8ee2c088aec0a354f9", Relay(LOCAL, 1, KEY).proof(NONCE))
    }

    @Test
    fun goesStraightAtHome() {
        val laptop = laptop()
        val relay = FakeRelay(laptop.port).kept()
        val seen = Seen()
        session(Reach(listOf(LOCAL to deadPort(), LOCAL to laptop.port), relay.relay), laptop, seen)
        assertEquals(false, seen.ready().away)
        assertNull(relay.lines.poll())
    }

    @Test
    fun usesTheRelayForEveryRoleWhenAway() {
        val laptop = laptop()
        val relay = FakeRelay(laptop.port).kept()
        val seen = Seen()
        val session = session(Reach(listOf(LOCAL to deadPort()), relay.relay), laptop, seen)
        assertEquals(true, seen.ready().away)
        session.startScreen()
        assertEquals(8 to 6, seen.sizes.poll(5, TimeUnit.SECONDS))
        session.startSound()
        session.startMic()
        repeat(50) { if (laptop.roles.size < 4) Thread.sleep(100) }
        assertEquals(setOf("control", "screen", "sound", "mic"), laptop.roles.toSet())
        assertEquals(4, relay.lines.size)
    }

    @Test
    fun passesOverSomethingElseAtTheHomeAddress() {
        val laptop = laptop()
        val relay = FakeRelay(laptop.port).kept()
        val stranger = listen().kept()
        stranger.serve { it.close() }
        val seen = Seen()
        session(Reach(listOf(LOCAL to stranger.localPort), relay.relay), laptop, seen)
        assertEquals(true, seen.ready().away)
    }

    @Test
    fun saysWhenTheLaptopIsAway() {
        val relay = FakeRelay(null).kept()
        assertFailsWith<Away> { Reach(listOf(LOCAL to deadPort()), relay.relay).open { } }
        val seen = Seen()
        val laptop = laptop()
        session(Reach(emptyList(), relay.relay), laptop, seen)
        assertEquals(State.Connecting, seen.states.poll(5, TimeUnit.SECONDS))
        assertEquals(State.Lost, seen.states.poll(5, TimeUnit.SECONDS))
    }

    @Test
    fun learnsAndForgetsTheRelayFromTheLaptop() {
        val laptop = laptop()
        val told = Relay(LOCAL, 47811, KEY)
        laptop.relayMessage = JSONObject().put("t", "relay").put("host", told.host).put("port", told.port).put("key", told.key)
        val reach = Reach(listOf(LOCAL to laptop.port))
        val seen = Seen()
        session(reach, laptop, seen)
        assertEquals(listOf<Relay?>(told), seen.relays.poll(5, TimeUnit.SECONDS))
        assertEquals(told, reach.relay)

        laptop.relayMessage = JSONObject().put("t", "relay")
        val again = Seen()
        session(reach, laptop, again)
        assertEquals(listOf<Relay?>(null), again.relays.poll(5, TimeUnit.SECONDS))
        assertNull(reach.relay)
    }
}
