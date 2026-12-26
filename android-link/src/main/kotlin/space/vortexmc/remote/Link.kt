package space.vortexmc.remote

import org.json.JSONObject
import java.io.DataInputStream
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.KeyManager
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocket
import javax.net.ssl.X509TrustManager

const val VERSION = 1
const val KIND_JSON = 1
const val KIND_AUDIO = 2
const val KIND_VIDEO = 3
private const val MAX_FRAME = 8 * 1024 * 1024

enum class Role { CONTROL, MIC, SCREEN, SOUND }

/** The laptop said no: `not_paired` or `version`. */
class Refused(val reason: String) : IOException("refused: $reason")

class Frame(val kind: Int, val body: ByteArray) {
    fun message() = JSONObject(String(body, Charsets.UTF_8))
}

/** Trusts exactly one certificate: the one whose fingerprint came from the QR code. */
private class Pinned(private val fingerprint: String) : X509TrustManager {
    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val cert = chain?.firstOrNull() ?: throw CertificateException("no certificate")
        val found = MessageDigest.getInstance("SHA-256").digest(cert.encoded)
            .joinToString("") { "%02x".format(it) }
        if (found != fingerprint) throw CertificateException("this is not the paired laptop")
    }

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) =
        throw CertificateException("not a server")

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

/**
 * One connection to the laptop. Sending is safe from several threads; receive on one.
 * [keys] hold the phone's own certificate (from the Android Keystore in the app).
 */
class Link private constructor(private val socket: SSLSocket) : AutoCloseable {
    var laptopName = ""
        private set
    private val input = DataInputStream(socket.inputStream.buffered())
    private val output = socket.outputStream

    fun send(kind: Int, body: ByteArray, from: Int = 0, length: Int = body.size) {
        val frame = ByteBuffer.allocate(5 + length).put(kind.toByte()).putInt(length).put(body, from, length)
        synchronized(output) {
            output.write(frame.array())
            output.flush()
        }
    }

    private fun send(message: JSONObject) = send(KIND_JSON, message.toString().toByteArray())

    private fun message(type: String, fill: JSONObject.() -> Unit = {}) =
        send(JSONObject().put("t", type).apply(fill))

    fun point(x: Double, y: Double) = message("point") { put("x", x); put("y", y) }
    fun move(dx: Double, dy: Double) = message("move") { put("dx", dx); put("dy", dy) }
    fun button(button: String, down: Boolean) = message("button") { put("button", button); put("down", down) }
    fun click(button: String = "left") {
        button(button, true)
        button(button, false)
    }
    fun scroll(dx: Double, dy: Double) = message("scroll") { put("dx", dx); put("dy", dy) }
    fun text(text: String) = message("text") { put("text", text) }
    fun key(key: String, mods: Int = 0) = message("key") { put("key", key); put("mods", mods) }
    /** Held until called again: 1 Shift, 2 Ctrl, 4 Alt, 8 Super. */
    fun modifiers(mods: Int) = message("modifiers") { put("mods", mods) }
    fun clipboard(text: String) = message("clipboard") { put("text", text) }
    fun action(action: String) = message("action") { put("action", action) }
    /** The answer is a `window` message, in parts of the screen. */
    fun windowAt() = message("window_at")
    /** Each connection except the mic's must ping every few seconds. */
    fun ping(id: Long) = message("ping") { put("id", id) }

    /** Microphone sound: 16-bit little-endian, mono, 48 kHz. */
    fun sound(samples: ByteArray, length: Int = samples.size) = send(KIND_AUDIO, samples, 0, length)

    /** How long [receive] waits before it gives up; 0 waits for ever. */
    var receiveTimeoutMillis: Int
        get() = socket.soTimeout
        set(value) { socket.soTimeout = value }

    fun receive(): Frame {
        val kind = input.readUnsignedByte()
        val length = input.readInt()
        if (length < 0 || length > MAX_FRAME) throw IOException("frame too long")
        return Frame(kind, ByteArray(length).also(input::readFully))
    }

    override fun close() = socket.close()

    companion object {
        fun connect(host: String, port: Int, timeoutMillis: Int = 3000): Socket {
            val socket = Socket()
            try {
                socket.tcpNoDelay = true
                socket.connect(InetSocketAddress(host, port), timeoutMillis)
            } catch (e: Exception) {
                socket.close()
                throw e
            }
            return socket
        }

        /**
         * Says hello over [socket], which may be a direct connection or one through a relay.
         * [code] is the pairing code, only for the first connection.
         */
        fun open(
            socket: Socket,
            fingerprint: String,
            keys: Array<KeyManager>,
            role: Role,
            phoneName: String,
            code: String? = null,
        ): Link {
            try {
                val context = SSLContext.getInstance("TLSv1.3")
                context.init(keys, arrayOf(Pinned(fingerprint)), null)
                val tls = context.socketFactory
                    .createSocket(socket, "phone-remote", socket.port, true) as SSLSocket
                tls.enabledProtocols = arrayOf("TLSv1.3")
                tls.soTimeout = 10_000
                tls.startHandshake()
                val link = Link(tls)
                val hello = JSONObject().put("t", "hello").put("version", VERSION)
                    .put("role", role.name.lowercase()).put("name", phoneName)
                code?.let { hello.put("pair", it) }
                link.send(hello)
                val reply = link.receive().message()
                if (reply.getString("t") == "refused") throw Refused(reply.getString("reason"))
                if (reply.getString("t") != "welcome") throw IOException("unexpected answer")
                tls.soTimeout = 0
                link.laptopName = reply.getString("name")
                return link
            } catch (e: Exception) {
                socket.close()
                throw e
            }
        }
    }
}
