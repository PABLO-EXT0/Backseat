package space.vortexmc.backseat

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import space.vortexmc.remote.Events
import space.vortexmc.remote.PairingLink
import space.vortexmc.remote.Reach
import space.vortexmc.remote.Relay
import space.vortexmc.remote.Session
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.spec.ECGenParameterSpec
import javax.net.ssl.KeyManager
import javax.net.ssl.KeyManagerFactory

/** The paired laptop, and how to reach it. */
class Laptop(context: Context) {
    private val saved = context.getSharedPreferences("laptop", Context.MODE_PRIVATE)

    val paired get() = saved.contains("fingerprint")

    /** A code was read, and the laptop has not yet accepted this phone. */
    val waiting get() = saved.contains("code")

    /** A new QR code or link. It replaces the laptop paired before. */
    fun pair(link: PairingLink) {
        saved.edit()
            .putString("fingerprint", link.fingerprint)
            .putString("code", link.code)
            .putString("addresses", link.addresses.joinToString(",") { "${it.first}:${it.second}" })
            .apply()
        relay = link.relay
    }

    /** For reaching the laptop from away. Kept with the pairing, so out of backups, and gone with it. */
    var relay: Relay?
        get() = Relay.of(
            saved.getString("relayHost", "").orEmpty(),
            saved.getInt("relayPort", 0),
            saved.getString("relayKey", "").orEmpty(),
        )
        set(relay) {
            val edit = saved.edit()
            if (relay == null) edit.remove("relayHost").remove("relayPort").remove("relayKey")
            else edit.putString("relayHost", relay.host).putInt("relayPort", relay.port).putString("relayKey", relay.key)
            edit.apply()
        }

    fun forget() = saved.edit().clear().apply()

    /** The laptop has accepted this phone, so the one-time code is spent. */
    fun accepted() = saved.edit().remove("code").apply()

    fun session(phoneName: String, events: Events): Session? {
        val fingerprint = saved.getString("fingerprint", null) ?: return null
        val addresses = saved.getString("addresses", "").orEmpty().split(',').mapNotNull {
            val port = it.substringAfterLast(':', "").toIntOrNull() ?: return@mapNotNull null
            // The laptop side moved off 47800, which Boxcar uses; a phone paired
            // with 0.1.0 still has the old number saved.
            it.substringBeforeLast(':') to if (port == 47800) 47810 else port
        }
        return Session(Reach(addresses, relay), fingerprint, keys(), phoneName, saved.getString("code", null), events)
    }

    /** The phone's own key and certificate. The private half never leaves the Keystore. */
    private fun keys(): Array<KeyManager> {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (!store.containsAlias(ALIAS)) {
            val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_SHA384)
                .build()
            KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore")
                .apply { initialize(spec) }
                .generateKeyPair()
        }
        val factory = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
        factory.init(store, null)
        return factory.keyManagers
    }

    private companion object {
        const val ALIAS = "backseat-phone"
    }
}
