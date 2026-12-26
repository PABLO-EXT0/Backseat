package space.vortexmc.backseat

import android.content.Context
import android.graphics.Matrix
import android.graphics.Rect
import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaFormat
import android.view.Surface
import android.view.TextureView
import kotlin.concurrent.thread

/**
 * The laptop's screen: H.264 decoded straight into a view under the page. The page says which
 * part of the screen goes where; the view itself never changes size.
 */
class Picture(context: Context, private val surfaceReady: () -> Unit) : TextureView(context), TextureView.SurfaceTextureListener {
    private val lock = Any()
    private var surface: Surface? = null
    private var codec: MediaCodec? = null
    private var waitingForKey = true
    private var laptop = 0 to 0
    private var place = FloatArray(8)

    val ready get() = synchronized(lock) { surface != null }

    init {
        isOpaque = false
        surfaceTextureListener = this
        show(place)
    }

    /** x, y, width, height in view pixels, then the same four as fractions of the laptop's screen. */
    fun show(at: FloatArray) {
        place = at
        val (x, y, w, h) = at
        val sx = at[4]
        val sy = at[5]
        val sw = at[6]
        val sh = at[7]
        if (w <= 0 || sw <= 0 || sh <= 0 || width == 0) {
            alpha = 0f
            return
        }
        alpha = 1f
        clipBounds = Rect(x.toInt(), y.toInt(), Math.ceil((x + w).toDouble()).toInt(), Math.ceil((y + h).toDouble()).toInt())
        val fullWidth = w / sw
        val fullHeight = h / sh
        setTransform(Matrix().apply {
            setScale(fullWidth / width, fullHeight / height)
            postTranslate(x - sx * fullWidth, y - sy * fullHeight)
        })
        invalidate()
    }

    fun size(width: Int, height: Int) = synchronized(lock) {
        laptop = width to height
        start()
    }

    private fun start() {
        stopDecoder()
        val target = surface ?: return
        val (width, height) = laptop
        if (width <= 0 || height <= 0) return
        surfaceTexture?.setDefaultBufferSize(width, height)
        val made = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height)
        format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        made.configure(format, target, null, 0)
        made.start()
        codec = made
        waitingForKey = true
        thread(name = "picture") {
            val info = MediaCodec.BufferInfo()
            try {
                while (true) {
                    val index = made.dequeueOutputBuffer(info, 20_000)
                    if (index >= 0) made.releaseOutputBuffer(index, true)
                    if (synchronized(lock) { codec !== made }) break
                }
            } catch (e: IllegalStateException) {
                // Stopped under us.
            }
        }
    }

    /** Called on the screen connection's thread. Waiting here makes the laptop skip frames. */
    fun video(key: Boolean, data: ByteArray, offset: Int) {
        while (true) {
            synchronized(lock) {
                val decoder = codec ?: return
                if (waitingForKey && !key) return
                try {
                    val index = decoder.dequeueInputBuffer(5_000)
                    if (index >= 0) {
                        val buffer = decoder.getInputBuffer(index) ?: return
                        buffer.clear()
                        buffer.put(data, offset, data.size - offset)
                        decoder.queueInputBuffer(index, 0, data.size - offset, System.nanoTime() / 1000, 0)
                        waitingForKey = false
                        return
                    }
                } catch (e: Exception) {
                    stopDecoder()
                    return
                }
            }
            Thread.sleep(2)
        }
    }

    fun stop() = synchronized(lock) { stopDecoder() }

    private fun stopDecoder() {
        val old = codec ?: return
        codec = null
        runCatching { old.stop() }
        old.release()
    }

    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        synchronized(lock) {
            surface = Surface(texture)
            start()
        }
        show(place)
        surfaceReady()
    }

    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {
        // The view turned: the decoder's own size stays.
        val (w, h) = laptop
        if (w > 0) texture.setDefaultBufferSize(w, h)
        show(place)
    }

    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        synchronized(lock) {
            stopDecoder()
            surface?.release()
            surface = null
        }
        return true
    }

    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {}
}
