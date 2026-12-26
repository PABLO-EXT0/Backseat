package space.vortexmc.remote

private const val SPEECH = 600
private const val AIM = 12_000f
private const val MOST = 4f
private const val RISE = 1.005f

/**
 * Lifts a quiet voice recorded with no processing. It learns how loud only while someone talks
 * and holds still in a pause, so the first words after one come out like all the others.
 */
class Loudness {
    private var gain = 2f

    /** 16-bit little-endian mono, about 10 ms of it, changed in place. */
    fun apply(samples: ByteArray, length: Int = samples.size) {
        var peak = 0
        for (i in 0 until length - 1 step 2) peak = maxOf(peak, Math.abs(at(samples, i)))
        if (peak > SPEECH) {
            val wanted = (AIM / peak).coerceIn(1f, MOST)
            // Down at once, so that it never clips; up slowly.
            gain = if (wanted < gain) wanted else minOf(wanted, gain * RISE)
        }
        for (i in 0 until length - 1 step 2) {
            val louder = (at(samples, i) * gain).toInt().coerceIn(-32_768, 32_767)
            samples[i] = louder.toByte()
            samples[i + 1] = (louder shr 8).toByte()
        }
    }

    private fun at(samples: ByteArray, i: Int) =
        (samples[i].toInt() and 0xff or (samples[i + 1].toInt() shl 8)).toShort().toInt()
}
