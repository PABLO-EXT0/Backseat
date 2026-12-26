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

/** The phone's microphone, sent to the laptop. A notification shows for as long as it listens. */
class MicService : Service() {
    @Volatile private var recording: AudioRecord? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, id: Int): Int {
        if (intent?.action == STOP || !Remote.connected || Remote.locked) {
            Remote.micEnded(this)
            stopSelf()
            return START_NOT_STICKY
        }
        startForeground(1, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
        if (recording == null) record()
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

    @SuppressLint("MissingPermission") // Asked for before the service starts.
    private fun record() {
        val smallest = AudioRecord.getMinBufferSize(48_000, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val recorder = AudioRecord(
            MediaRecorder.AudioSource.VOICE_COMMUNICATION, 48_000, AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT, maxOf(smallest, 9600),
        )
        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            Remote.micEnded(this)
            stopSelf()
            return
        }
        recording = recorder
        recorder.startRecording()
        Remote.startMic()
        thread(name = "mic") {
            val chunk = ByteArray(960) // 10 ms
            var count = 0
            while (recording === recorder) {
                val read = recorder.read(chunk, 0, chunk.size)
                if (read < 0) break
                if (read == 0) continue
                if (Remote.awayTooLong()) {
                    mainExecutor.execute { Remote.lock(this@MicService) }
                    break
                }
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
            recorder.release()
        }
    }

    override fun onDestroy() {
        val recorder = recording
        recording = null
        runCatching { recorder?.stop() }
    }

    companion object {
        private const val STOP = "stop"

        fun start(context: Context) = context.startForegroundService(Intent(context, MicService::class.java))

        fun stop(context: Context) {
            context.stopService(Intent(context, MicService::class.java))
        }
    }
}
