package com.appthere.loki.l3d

import android.annotation.SuppressLint
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView

/**
 * The engine library's two JNI functions (ffi/src/android.rs) that hand a `Surface` to a 3D view and take it back. It
 * is the library JNA loads for the rest, so loading it here again only finds it.
 */
internal object AndroidViewSurface {
    private val loaded = runCatching { System.loadLibrary("l3d_ffi") }.isSuccess

    @JvmStatic private external fun attach(surface: Surface, view: Long): Int

    @JvmStatic private external fun detach(view: Long)

    /** Draws [view] onto [surface] from now on; false when it can't, and the view goes on reading frames back. */
    fun attachTo(surface: Surface, view: Long): Boolean = loaded && runCatching { attach(surface, view) == 0 }.getOrDefault(false)

    /** Stops drawing [view] on its surface; returns once the engine has let the surface go. */
    fun detachFrom(view: Long) {
        if (loaded) runCatching { detach(view) }
    }
}

/**
 * A `SurfaceView` the engine draws [view] onto with wgpu (the plan's Android path: no readback and no copy into a
 * Compose image). Its touch, pen, hover and wheel events go to the engine as packed samples straight from the
 * MotionEvent, with every historical sample Android batched into it and the pen's tilt and hover distance.
 */
@SuppressLint("ClickableViewAccessibility")
@Composable
actual fun WindowSurface(view: Long, frames: ViewFrames, onActive: (Boolean) -> Unit, onPress: () -> Unit, onRelease: () -> Unit, modifier: Modifier) {
    val active by rememberUpdatedState(onActive)
    val press by rememberUpdatedState(onPress)
    val release by rememberUpdatedState(onRelease)
    key(view) {
        AndroidView(
            factory = { context ->
                val packer = InputPacker()
                fun send(m: MotionEvent): Boolean {
                    if (m.actionMasked == MotionEvent.ACTION_DOWN) press()
                    packer.clear()
                    packMotion(packer, m)
                    if (packer.count > 0) frames.input(view, packer.packed(), packer.count)
                    if (m.actionMasked == MotionEvent.ACTION_UP || m.actionMasked == MotionEvent.ACTION_POINTER_UP) release()
                    return true
                }
                SurfaceView(context).apply {
                    // The surface is the 3D view itself, which Compose describes; the SurfaceView adds nothing for
                    // accessibility services to read.
                    importantForAccessibility = android.view.View.IMPORTANT_FOR_ACCESSIBILITY_NO
                    holder.addCallback(
                        object : SurfaceHolder.Callback {
                            override fun surfaceCreated(holder: SurfaceHolder) {
                                active(AndroidViewSurface.attachTo(holder.surface, view))
                            }

                            // The engine reconfigures the surface to the view's size when it draws.
                            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit

                            override fun surfaceDestroyed(holder: SurfaceHolder) {
                                active(false)
                                AndroidViewSurface.detachFrom(view)
                            }
                        },
                    )
                    setOnTouchListener { _, m -> send(m) }
                    setOnGenericMotionListener { _, m -> send(m) }
                }
            },
            onRelease = {
                active(false)
                AndroidViewSurface.detachFrom(view)
            },
            modifier = modifier,
        )
    }
}

/** Packs every pointer of [m], each with the samples Android batched into it first, oldest first. */
internal fun packMotion(packer: InputPacker, m: MotionEvent) {
    val action = m.actionMasked
    if (action == MotionEvent.ACTION_HOVER_EXIT) return
    val canceled = action == MotionEvent.ACTION_CANCEL || (m.flags and MotionEvent.FLAG_CANCELED) != 0
    var flags = 0
    val meta = m.metaState
    if ((meta and KeyEvent.META_SHIFT_ON) != 0) flags = flags or InputPacker.SHIFT
    if ((meta and KeyEvent.META_CTRL_ON) != 0) flags = flags or InputPacker.CTRL
    if ((meta and KeyEvent.META_ALT_ON) != 0) flags = flags or InputPacker.ALT
    if ((meta and KeyEvent.META_META_ON) != 0) flags = flags or InputPacker.META
    val distance = m.device?.getMotionRange(MotionEvent.AXIS_DISTANCE, m.source)?.max?.takeIf { it > 0f }
    for (p in 0 until m.pointerCount) {
        val device = when (m.getToolType(p)) {
            MotionEvent.TOOL_TYPE_STYLUS -> InputPacker.PEN
            MotionEvent.TOOL_TYPE_ERASER -> InputPacker.ERASER
            MotionEvent.TOOL_TYPE_MOUSE -> InputPacker.MOUSE
            else -> if (m.isFromSource(InputDevice.SOURCE_MOUSE)) InputPacker.MOUSE else InputPacker.TOUCH
        }
        val phase = when {
            canceled -> InputPacker.CANCEL
            action == MotionEvent.ACTION_SCROLL -> InputPacker.SCROLL
            action == MotionEvent.ACTION_HOVER_MOVE || action == MotionEvent.ACTION_HOVER_ENTER -> InputPacker.HOVER
            action == MotionEvent.ACTION_DOWN || (action == MotionEvent.ACTION_POINTER_DOWN && p == m.actionIndex) -> InputPacker.DOWN
            action == MotionEvent.ACTION_UP || (action == MotionEvent.ACTION_POINTER_UP && p == m.actionIndex) -> InputPacker.UP
            action == MotionEvent.ACTION_BUTTON_PRESS || action == MotionEvent.ACTION_BUTTON_RELEASE -> return
            else -> InputPacker.MOVE
        }
        var buttons = 0
        if (device == InputPacker.MOUSE) {
            if ((m.buttonState and MotionEvent.BUTTON_PRIMARY) != 0) buttons = buttons or InputPacker.PRIMARY
            if ((m.buttonState and MotionEvent.BUTTON_SECONDARY) != 0) buttons = buttons or InputPacker.SECONDARY
            if ((m.buttonState and MotionEvent.BUTTON_TERTIARY) != 0) buttons = buttons or InputPacker.MIDDLE
        } else {
            if (phase == InputPacker.DOWN || phase == InputPacker.MOVE) buttons = InputPacker.PRIMARY
            // The S Pen's side button reads as the secondary button on some tablets, as Loki Kit's pen reading has it.
            if ((m.buttonState and (MotionEvent.BUTTON_STYLUS_PRIMARY or MotionEvent.BUTTON_SECONDARY)) != 0) buttons = buttons or InputPacker.BARREL
        }
        val pen = device == InputPacker.PEN || device == InputPacker.ERASER
        val id = m.getPointerId(p).toLong()

        fun reading(pressure: Float, tilt: Float, orientation: Float, dist: Float): FloatArray {
            val (tx, ty) = (if (pen) penTilt(tilt.toDouble(), orientation.toDouble()) else null) ?: Pair(0f, 0f)
            val force = when {
                device == InputPacker.MOUSE -> if ((buttons and InputPacker.PRIMARY) != 0) 1f else 0f
                phase == InputPacker.HOVER -> 0f
                else -> pressure
            }
            val hover = if (pen && phase == InputPacker.HOVER && distance != null) (dist / distance).coerceIn(0f, 1f) else -1f
            return floatArrayOf(force, tx, ty, hover)
        }
        if (phase == InputPacker.MOVE || phase == InputPacker.HOVER) {
            for (h in 0 until m.historySize) {
                val r = reading(
                    m.getHistoricalPressure(p, h),
                    m.getHistoricalAxisValue(MotionEvent.AXIS_TILT, p, h),
                    m.getHistoricalAxisValue(MotionEvent.AXIS_ORIENTATION, p, h),
                    m.getHistoricalAxisValue(MotionEvent.AXIS_DISTANCE, p, h),
                )
                packer.add(
                    id, device, phase, flags or InputPacker.COALESCED, m.getHistoricalX(p, h), m.getHistoricalY(p, h), r[0], r[1], r[2], buttons,
                    m.getHistoricalEventTime(h) * 1_000_000, hover = r[3],
                )
            }
        }
        val r = reading(m.getPressure(p), m.getAxisValue(MotionEvent.AXIS_TILT, p), m.getAxisValue(MotionEvent.AXIS_ORIENTATION, p), m.getAxisValue(MotionEvent.AXIS_DISTANCE, p))
        // A wheel notch down is a negative AXIS_VSCROLL on Android; the engine takes down as positive.
        val scrollX = if (phase == InputPacker.SCROLL) m.getAxisValue(MotionEvent.AXIS_HSCROLL, p) else 0f
        val scrollY = if (phase == InputPacker.SCROLL) -m.getAxisValue(MotionEvent.AXIS_VSCROLL, p) else 0f
        packer.add(id, device, phase, flags, m.getX(p), m.getY(p), r[0], r[1], r[2], buttons, m.eventTime * 1_000_000, scrollX, scrollY, r[3])
    }
}
