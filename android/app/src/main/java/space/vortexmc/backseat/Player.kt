package space.vortexmc.backseat

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import java.util.concurrent.LinkedBlockingDeque
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

private const val CUSHION_BYTES = 48 * 4 * 60 // 60 ms of 48 kHz stereo
private const val CUSHION_WAIT_NS = 90_000_000L

/**
 * Plays the laptop's sound. While the microphone is on too it plays as a phone call does, so the
 * phone takes what it plays out of what it records and the other person doesn't hear themselves.
 */
class Player(context: Context) {
    private val audio = context.applicationContext.getSystemService(AudioManager::class.java)
    // About 200 ms; older sound is dropped, so that it never falls behind.
    private val queue = LinkedBlockingDeque<ByteArray>(16)
    @Volatile private var stopped = false
    @Volatile var call = false

    init {
        thread(name = "speaker") { play() }
    }

    fun push(samples: ByteArray) {
        while (!queue.offerLast(samples)) queue.pollFirst()
    }

    fun stop() {
        stopped = true
    }

    private fun play() {
        var track: AudioTrack? = null
        var asCall = false
        var ranDry = 0
        while (!stopped) {
            if (track == null || asCall != call) {
                track?.release()
                asCall = call
                route(asCall)
                track = open(asCall) ?: break
                ranDry = -1 // A new track starts with a cushion too.
            }
            val samples = queue.poll(100, TimeUnit.MILLISECONDS) ?: continue
            if (track.underrunCount > ranDry) {
                ranDry = track.underrunCount
                gather(samples.size)
            }
            if (track.write(samples, 0, samples.size) < 0) {
                track.release()
                track = null
            }
        }
        track?.release()
        route(false)
    }

    /**
     * After running dry, waits for a little sound to be in hand before playing on. Played the
     * moment each piece lands, every late one is another gap.
     */
    private fun gather(inHand: Int) {
        val end = System.nanoTime() + CUSHION_WAIT_NS
        while (!stopped && inHand + queue.sumOf { it.size } < CUSHION_BYTES && System.nanoTime() < end) Thread.sleep(5)
    }

    private fun open(asCall: Boolean): AudioTrack? = runCatching {
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setSampleRate(48_000)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .build()
        val smallest = AudioTrack.getMinBufferSize(48_000, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT)
        AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(if (asCall) AudioAttributes.USAGE_VOICE_COMMUNICATION else AudioAttributes.USAGE_MEDIA)
                    .setContentType(if (asCall) AudioAttributes.CONTENT_TYPE_SPEECH else AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build(),
            )
            .setAudioFormat(format)
            .setBufferSizeInBytes(maxOf(smallest, 15_360)) // 80 ms
            .build()
            .apply { play() }
    }.getOrNull()

    /** A call goes to headphones when there are some, and else to the loud speaker, not the earpiece. */
    private fun route(asCall: Boolean) {
        if (!asCall) {
            audio.clearCommunicationDevice()
            audio.mode = AudioManager.MODE_NORMAL
            return
        }
        audio.mode = AudioManager.MODE_IN_COMMUNICATION
        val devices = audio.availableCommunicationDevices
        val headphones = listOf(
            AudioDeviceInfo.TYPE_BLE_HEADSET,
            AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
            AudioDeviceInfo.TYPE_WIRED_HEADSET,
            AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
            AudioDeviceInfo.TYPE_USB_HEADSET,
        )
        val chosen = headphones.firstNotNullOfOrNull { type -> devices.firstOrNull { it.type == type } }
            ?: devices.firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }
        chosen?.let { audio.setCommunicationDevice(it) }
    }
}
