package space.vortexmc.remote

import java.io.IOException
import java.net.Socket
import java.util.concurrent.LinkedBlockingQueue
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlin.concurrent.thread

private const val DIRECT_MS = 1_500
private const val RELAY_CONNECT_MS = 5_000
/** The relay gives the laptop 8 s to answer before it says `away`. */
private const val RELAY_ANSWER_MS = 12_000
private const val MAX_LINE = 256

/** The relay answered, but the laptop is not there. */
class Away : IOException("the laptop is not reachable")

/** The relay on the owner's server, which pipes bytes to the laptop. TLS stays end to end. */
data class Relay(val host: String, val port: Int, val key: String) {
    /** A connection to the laptop through the relay, ready for TLS. */
    fun dial(): Socket {
        val socket = Link.connect(host, port, RELAY_CONNECT_MS)
        try {
            socket.soTimeout = RELAY_ANSWER_MS
            val greeting = readLine(socket)
            if (!greeting.matches(GREETING)) throw IOException("not a Backseat relay")
            socket.outputStream.write("phone ${proof(greeting.substringAfter(' '))}\n".toByteArray(Charsets.US_ASCII))
            socket.outputStream.flush()
            when (readLine(socket)) {
                "ok" -> socket.soTimeout = 0
                "away" -> throw Away()
                else -> throw IOException("unexpected answer from the relay")
            }
            return socket
        } catch (e: Exception) {
            socket.close()
            throw e
        }
    }

    internal fun proof(nonce: String): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(ByteArray(32) { key.substring(it * 2, it * 2 + 2).toInt(16).toByte() }, "HmacSHA256"))
        return mac.doFinal("phone$nonce".toByteArray(Charsets.US_ASCII)).joinToString("") { "%02x".format(it) }
    }

    // One byte at a time: whatever follows the line belongs to TLS.
    private fun readLine(socket: Socket): String {
        val line = StringBuilder()
        while (line.length < MAX_LINE) {
            val byte = socket.inputStream.read()
            if (byte < 0) throw IOException("the relay closed the connection")
            if (byte == '\n'.code) return line.toString()
            line.append(byte.toChar())
        }
        throw IOException("line too long")
    }

    // The key stays out of anything that gets logged.
    override fun toString() = "Relay"

    companion object {
        private val GREETING = Regex("BSR1 [0-9a-f]{32}")

        /** Null unless all three can be right. */
        fun of(host: String, port: Int, key: String): Relay? =
            if (host.isEmpty() || port !in 1..65535 || !key.matches(Regex("[0-9a-f]{64}"))) null
            else Relay(host, port, key)
    }
}

/**
 * The ways to the laptop: its addresses on the home network, then the relay, if one is set up.
 * [relay] may change while connected, when the laptop says so.
 */
class Reach(private val direct: List<Pair<String, Int>>, @Volatile var relay: Relay? = null) {
    /**
     * Runs [use] on a connection and says whether it went through the relay. A home address that
     * answers but turns out not to be the laptop, as can happen on another network, is passed over.
     * [awayFirst] skips the wait for home addresses when the relay is what works now.
     */
    fun <T> open(awayFirst: Boolean = false, use: (Socket) -> T): Pair<T, Boolean> {
        val relay = relay
        var failed: IOException? = null
        for (away in if (awayFirst) listOf(true, false) else listOf(false, true)) {
            try {
                val socket = (if (away) relay?.dial() else home()) ?: continue
                return use(socket) to away
            } catch (refused: Refused) {
                // Only the paired laptop can say this, so another way would not help.
                throw refused
            } catch (e: IOException) {
                failed = e
            }
        }
        throw failed ?: IOException("no address for the laptop")
    }

    /** All home addresses at once, so that being away costs one short wait and not one each. */
    private fun home(): Socket? {
        if (direct.isEmpty()) return null
        val results = LinkedBlockingQueue<Result<Socket>>()
        var done = false
        for ((host, port) in direct) {
            thread(name = "remote-dial") {
                val result = runCatching { Link.connect(host, port, DIRECT_MS) }
                synchronized(results) {
                    if (done) result.getOrNull()?.close() else results.add(result)
                }
            }
        }
        var failed: Throwable? = null
        try {
            repeat(direct.size) {
                val result = results.take()
                result.getOrNull()?.let { return it }
                failed = result.exceptionOrNull()
            }
        } finally {
            synchronized(results) {
                done = true
                // The one returned has been taken out already.
                results.forEach { it.getOrNull()?.close() }
            }
        }
        throw IOException("no answer at home", failed)
    }
}
