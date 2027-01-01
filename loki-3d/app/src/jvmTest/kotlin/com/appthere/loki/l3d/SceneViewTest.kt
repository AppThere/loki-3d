package com.appthere.loki.l3d

import kotlin.test.Test
import kotlin.test.assertNotEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

// Packs pointer samples the way the window does and sends them through the real library, so a change to the packed
// layout on either side breaks here. Needs no GPU: it reads the camera, not the pixels.
class SceneViewTest {
    @Test
    fun aPackedMouseDragOrbitsTheView() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        val frames = assertNotNull(viewFrames(), "the library has no 3D view functions")
        SceneClient(engine).use { c ->
            val view = c.attachView(320, 200, 1f, LightView.toStyle())
            fun yaw() = c.call("viewport.camera", buildJsonObject { put("viewport", view) }).jsonObject["yaw"]!!.jsonPrimitive.double
            val before = yaw()
            val p = InputPacker()
            p.add(1, InputPacker.MOUSE, InputPacker.DOWN, 0, 100f, 100f, 1f, 0f, 0f, InputPacker.PRIMARY, 1_000_000)
            p.add(1, InputPacker.MOUSE, InputPacker.MOVE, 0, 220f, 100f, 1f, 0f, 0f, InputPacker.PRIMARY, 17_000_000)
            assertTrue(frames.input(view, p.packed(), p.count))
            assertNotEquals(before, yaw())
            c.detachView(view)
            assertTrue(!frames.input(view, p.packed(), p.count), "a closed view refuses input")
        }
    }

    @Test
    fun aPenReadingShowsInTheStats() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        val frames = assertNotNull(viewFrames(), "the library has no 3D view functions")
        SceneClient(engine).use { c ->
            val view = c.attachView(320, 200, 1f, DarkView.toStyle())
            val p = InputPacker()
            p.add(2, InputPacker.PEN, InputPacker.HOVER, 0, 50f, 50f, 0f, 30f, -10f, 0, 5_000_000)
            assertTrue(frames.input(view, p.packed(), p.count))
            val stats = c.viewStats(view)
            assertTrue(stats.penSeen)
            assertTrue(stats.tiltX > stats.tiltY, "tilt x ${stats.tiltX} and y ${stats.tiltY} keep their sides")
        }
    }
}
