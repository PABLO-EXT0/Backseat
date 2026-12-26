package space.vortexmc.remote

/** What the laptop's QR code says. */
data class PairingLink(val fingerprint: String, val code: String, val addresses: List<Pair<String, Int>>) {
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
            val addresses = fields["at"].orEmpty().split(',').mapNotNull {
                val port = it.substringAfterLast(':', "").toIntOrNull()
                val host = it.substringBeforeLast(':', "")
                if (host.isEmpty() || port == null || port !in 1..65535) null else host to port
            }
            return PairingLink(fingerprint, code, addresses)
        }
    }
}
