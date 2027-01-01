package com.appthere.loki.l3d

import kotlin.math.PI
import kotlin.math.atan
import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.tan

/** A frame of the 3D view: straight-alpha RGBA pixels, [width] × [height]. */
class ViewFrame(val width: Int, val height: Int, val rgba: ByteArray)

/**
 * The 3D view's C functions (`l3d_viewport_frame`, `l3d_viewport_present` and `l3d_input` in ffi/include/loki.h). They
 * take the view's id rather than the session, so the render thread draws while the session answers a command.
 */
interface ViewFrames {
    /** The view's next frame, or null when nothing changed since the last one (or drawing failed: `viewport.stats` says why). */
    fun frame(view: Long): ViewFrame?

    /**
     * Draws the view straight onto its window surface (Android's, from [WindowSurface]) if anything changed: [DREW],
     * [UNCHANGED], [NO_SURFACE] (read frames with [frame] instead) or [FAILED] (`viewport.stats` says why).
     */
    fun present(view: Long): Int

    /** Queues [count] packed samples ([InputPacker]); false when the view is gone or a sample was refused. */
    fun input(view: Long, samples: ByteArray, count: Int): Boolean
}

/** What [ViewFrames.present] answers. */
const val DREW = 1
const val UNCHANGED = 0
const val NO_SURFACE = -1
const val FAILED = -2

/** The engine library's view functions; null when the library is missing. */
expect fun viewFrames(): ViewFrames?

/**
 * Packs pointer samples the way `l3d-engine`'s input.rs reads them: 56 bytes each, little-endian. Gestures are the
 * engine's; this only records what the platform reported.
 */
class InputPacker {
    private var bytes = ByteArray(SAMPLE_BYTES * 16)
    var count = 0
        private set

    fun clear() {
        count = 0
    }

    /** The packed samples, exactly [count] × 56 bytes. */
    fun packed(): ByteArray = bytes.copyOf(count * SAMPLE_BYTES)

    @Suppress("LongParameterList")
    fun add(
        pointer: Long,
        device: Int,
        phase: Int,
        flags: Int,
        x: Float,
        y: Float,
        pressure: Float,
        tiltX: Float,
        tiltY: Float,
        buttons: Int,
        timeNs: Long,
        scrollX: Float = 0f,
        scrollY: Float = 0f,
        hover: Float = -1f,
    ) {
        if ((count + 1) * SAMPLE_BYTES > bytes.size) bytes = bytes.copyOf(bytes.size * 2)
        val at = count * SAMPLE_BYTES
        putInt(at, pointer.toInt())
        bytes[at + 4] = device.toByte()
        bytes[at + 5] = phase.toByte()
        bytes[at + 6] = (flags and 0xFF).toByte()
        bytes[at + 7] = ((flags shr 8) and 0xFF).toByte()
        val readings = floatArrayOf(x, y, pressure, tiltX, tiltY, 0f, hover)
        readings.forEachIndexed { i, v -> putInt(at + 8 + i * 4, (if (v.isFinite()) v else 0f).toRawBits()) }
        putInt(at + 36, buttons)
        putInt(at + 40, timeNs.toInt())
        putInt(at + 44, (timeNs ushr 32).toInt())
        putInt(at + 48, (if (scrollX.isFinite()) scrollX else 0f).toRawBits())
        putInt(at + 52, (if (scrollY.isFinite()) scrollY else 0f).toRawBits())
        count++
    }

    private fun putInt(at: Int, v: Int) {
        for (i in 0 until 4) bytes[at + i] = ((v shr (8 * i)) and 0xFF).toByte()
    }

    companion object {
        const val SAMPLE_BYTES = 56

        const val MOUSE = 0
        const val TOUCH = 1
        const val PEN = 2
        const val ERASER = 3

        const val HOVER = 0
        const val DOWN = 1
        const val MOVE = 2
        const val UP = 3
        const val CANCEL = 4
        const val SCROLL = 5

        const val SHIFT = 1
        const val CTRL = 2
        const val ALT = 4
        const val META = 8
        const val COALESCED = 32

        const val PRIMARY = 1
        const val SECONDARY = 2
        const val MIDDLE = 4
        const val BARREL = 8
    }
}

/** A pen's tilt is read up to this many radians from upright: tan() grows without end near a right angle. */
private const val MAX_PEN_TILT = 1.5

/**
 * A pen's lean as Android reports it (tilt: radians from upright; orientation: the direction it leans, 0 up the screen,
 * clockwise) as the engine takes it: degrees of tilt in the x and y planes, the way Loki Kit's pen reading converts it.
 * Null when Android gave no number.
 */
fun penTilt(tilt: Double, orientation: Double): Pair<Float, Float>? {
    if (!tilt.isFinite() || !orientation.isFinite()) return null
    val t = tan(tilt.coerceIn(0.0, MAX_PEN_TILT))
    val degrees = 180.0 / PI
    return Pair((atan(t * sin(orientation)) * degrees).toFloat(), (atan(-t * cos(orientation)) * degrees).toFloat())
}
