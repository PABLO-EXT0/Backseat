package space.vortexmc.backseat

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.IBinder
import kotlin.concurrent.thread
import space.vortexmc.remote.Loudness

/** The phone's microphone, sent to the laptop. A notification shows for as long as it listens. */
class MicService : Service() {
    @Volatile private var listening = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, id: Int): Int {
        if (intent?.action == STOP || !Remote.connected || Remote.awayTooLong()) {
            Remote.micEnded(this)
            stopSelf()
            return START_NOT_STICKY
        }
        startForeground(1, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
        if (!listening) record()
        return START_NOT_STICKY
    }

    private fun notification(): Notification {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel("mic", "Microphone", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 1, Intent(this, MicService::class.java).setAction(STOP), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, "mic")
            .setSmallIcon(R.drawable.ic_stat_backseat)
            .setColor(0xFFF3CF63.toInt())
            .setContentTitle("Your laptop hears this phone")
            .setContentIntent(open)
            .setOngoing(true)
            .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            .addAction(Notification.Action.Builder(null, "Turn mic off", stop).build())
            .build()
    }

    /**
     * The laptop's sound on this phone needs the call's processing, to take it out of what is
     * recorded. Without it there is nothing to take out, and that processing only does harm: it
     * shuts the microphone in a pause and loses the first words after it.
     */
    @SuppressLint("MissingPermission") // Asked for before the service starts.
    private fun open(asCall: Boolean): AudioRecord? {
        val smallest = AudioRecord.getMinBufferSize(48_000, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val source = if (asCall) MediaRecorder.AudioSource.VOICE_COMMUNICATION else MediaRecorder.AudioSource.VOICE_RECOGNITION
        val recorder = runCatching {
            AudioRecord(source, 48_000, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(smallest, 9600))
        }.getOrNull() ?: return null
        if (recorder.state == AudioRecord.STATE_INITIALIZED) {
            runCatching { recorder.startRecording() }
            if (recorder.recordingState == AudioRecord.RECORDSTATE_RECORDING) return recorder
        }
        recorder.release()
        return null
    }

    private fun record() {
        var asCall = Remote.speakerHere
        var recorder = open(asCall)
        if (recorder == null) {
            Remote.micEnded(this)
            stopSelf()
            return
        }
        listening = true
        Remote.startMic()
        thread(name = "mic") {
            val chunk = ByteArray(960) // 10 ms
            val loudness = Loudness()
            var count = 0
            while (listening) {
                // The speaker moved to or from the phone: record the other way.
                if (asCall != Remote.speakerHere) {
                    asCall = !asCall
                    recorder?.release()
                    recorder = open(asCall)
                }
                val read = recorder?.read(chunk, 0, chunk.size) ?: -1
                if (read < 0) {
                    if (listening) mainExecutor.execute { Remote.micEnded(this@MicService) }
                    break
                }
                if (read == 0) continue
                if (Remote.awayTooLong()) {
                    mainExecutor.execute { Remote.close(this@MicService) }
                    break
                }
                if (!asCall) loudness.apply(chunk, read)
                Remote.sound(chunk.copyOf(read))
                // For the little microphone in the picture: how loud it is, ten times a second.
                if (++count % 10 == 0) {
                    var peak = 0
                    for (i in 0 until read - 1 step 2) {
                        val sample = (chunk[i].toInt() and 0xff or (chunk[i + 1].toInt() shl 8)).toShort().toInt()
                        peak = maxOf(peak, Math.abs(sample))
                    }
                    mainExecutor.execute { Remote.window?.tell("level", minOf(1.0, peak / 12000.0)) }
                }
            }
            recorder?.release()
        }
    }

    override fun onDestroy() {
        // The recording thread sees this within 10 ms and lets the microphone go.
        listening = false
    }

    companion object {
        private const val STOP = "stop"

        fun start(context: Context) = context.startForegroundService(Intent(context, MicService::class.java))

        fun stop(context: Context) {
            context.stopService(Intent(context, MicService::class.java))
        }
    }
}
