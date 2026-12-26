package space.vortexmc.remote

import kotlin.test.Test
import kotlin.test.assertEquals

class LoudnessTest {
    private fun piece(level: Int) = ByteArray(960) { if (it % 2 == 0) level.toByte() else (level shr 8).toByte() }

    private fun Loudness.level(of: Int): Int {
        val samples = piece(of)
        apply(samples)
        return (samples[0].toInt() and 0xff or (samples[1].toInt() shl 8)).toShort().toInt()
    }

    @Test
    fun aPauseDoesNotChangeHowLoudTheNextWordIs() {
        val loudness = Loudness()
        repeat(500) { loudness.level(4_000) }
        val before = loudness.level(4_000)
        repeat(1_000) { loudness.level(50) }
        assertEquals(before, loudness.level(4_000))
    }

    @Test
    fun aShoutIsTurnedDownAtOnceAndNeverClips() {
        val loudness = Loudness()
        repeat(500) { loudness.level(1_000) }
        assertEquals(30_000, loudness.level(30_000))
        assertEquals(-30_000, loudness.level(-30_000))
    }
}
