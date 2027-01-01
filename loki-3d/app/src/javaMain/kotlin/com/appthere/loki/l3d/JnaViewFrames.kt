package com.appthere.loki.l3d

import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer
import com.sun.jna.ptr.IntByReference

// Mirrors the three declarations in ffi/include/loki.h, and the buffer free they share with the kit's binding.
@Suppress("FunctionName", "ktlint:standard:function-naming")
private interface ViewAbi : Library {
    fun l3d_viewport_frame(view: Long, width: IntByReference, height: IntByReference): Pointer?

    fun l3d_viewport_present(view: Long): Int

    fun l3d_input(view: Long, samples: ByteArray?, count: Int): Int

    fun loki_buffer_free(p: Pointer?, len: Long)
}

private class JnaViewFrames(private val abi: ViewAbi) : ViewFrames {
    override fun frame(view: Long): ViewFrame? {
        val w = IntByReference()
        val h = IntByReference()
        val p = abi.l3d_viewport_frame(view, w, h) ?: return null
        val len = w.value.toLong() * h.value.toLong() * 4
        return try {
            if (len <= 0 || len > Int.MAX_VALUE) null else ViewFrame(w.value, h.value, p.getByteArray(0, len.toInt()))
        } finally {
            abi.loki_buffer_free(p, len)
        }
    }

    override fun present(view: Long): Int = abi.l3d_viewport_present(view)

    override fun input(view: Long, samples: ByteArray, count: Int): Boolean = count == 0 || abi.l3d_input(view, samples, count) == 0
}

/** The same library the kit's session loads (`-Dloki.lib=<dir>` on the desktop, jniLibs on Android). */
actual fun viewFrames(): ViewFrames? = runCatching {
    System.getProperty("loki.lib")?.let { System.setProperty("jna.library.path", it) }
    JnaViewFrames(Native.load("l3d_ffi", ViewAbi::class.java))
}.getOrNull()
