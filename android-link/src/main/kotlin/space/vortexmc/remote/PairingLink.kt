package space.vortexmc.remote

/** What the laptop's QR code says. */
data class PairingLink(
    val fingerprint: String,
    val code: String,
    val addresses: List<Pair<String, Int>>,
    /** For reaching the laptop from away, when it has that set up. */
    val relay: Relay? = null,
) {
    companion object {
        private const val START = "phoneremote://pair?"

        fun parse(text: String): PairingLink? {
            if (!text.startsWith(START)) return null
            val fields = text.removePrefix(START).split('&').associate {
                it.substringBefore('=') to it.substringAfter('=', "")
            }
            if (fields["v"] != "1") return null
            val fingerprint = fields["fp"]?.takeIf { it.matches(Regex("[0-9a-f]{64}")) } ?: return null
            val code = fields["code"]?.takeIf { it.matches(Regex("[A-Za-z0-9_-]{22}")) } ?: return null
            val addresses = fields["at"].orEmpty().split(',').mapNotNull(::address)
            val relay = fields["relay"]?.let(::address)?.let { (host, port) -> Relay.of(host, port, fields["rk"].orEmpty()) }
            return PairingLink(fingerprint, code, addresses, relay)
        }

        private fun address(text: String): Pair<String, Int>? {
            val port = text.substringAfterLast(':', "").toIntOrNull()
            val host = text.substringBeforeLast(':', "").removeSurrounding("[", "]")
            return if (host.isEmpty() || port == null || port !in 1..65535) null else host to port
        }
    }
}
