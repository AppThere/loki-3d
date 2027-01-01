package com.appthere.loki.l3d

import kotlin.math.PI
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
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
            assertEquals(NO_SURFACE, frames.present(view), "the desktop has no window surface, so frames are read back")
            c.detachView(view)
            assertTrue(!frames.input(view, p.packed(), p.count), "a closed view refuses input")
            assertEquals(FAILED, frames.present(view), "a closed view can't present")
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

    @Test
    fun theToolAndShadingPickedShowInTheStats() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            val view = c.attachView(320, 200, 1f, LightView.toStyle())
            assertEquals("select", c.viewStats(view).tool)
            c.execute("view.tool", buildJsonObject { put("tool", "rotate") })
            assertEquals("rotate", c.viewStats(view).tool, "the tool buttons read which one is on from here")
            assertEquals("solid", c.viewStats(view).shading)
            c.execute("view.shading", buildJsonObject { put("shading", "xray") })
            assertEquals("xray", c.viewStats(view).shading, "the shading buttons read which one is on from here")
        }
    }

    // Android's pen lean (radians from upright, and the direction it leans, clockwise from up the screen) read as the
    // engine takes it, so a pen leaning right reads as x tilt and one leaning down the screen as y tilt.
    @Test
    fun aPenLeaningRightOrDownKeepsItsSideAndAnUprightOneHasNoTilt() {
        val (rightX, rightY) = assertNotNull(penTilt(0.5, PI / 2))
        assertTrue(rightX > 0f && kotlin.math.abs(rightY) < kotlin.math.abs(rightX), "leaning right: x $rightX, y $rightY")
        val (downX, downY) = assertNotNull(penTilt(0.5, PI))
        assertTrue(downY > 0f && kotlin.math.abs(downX) < downY, "leaning down the screen: x $downX, y $downY")
        val (steepX, _) = assertNotNull(penTilt(1.0, PI / 2))
        assertTrue(steepX > rightX, "more lean reads as more tilt")
        val (flatX, _) = assertNotNull(penTilt(10.0, PI / 2))
        assertTrue(flatX.isFinite() && flatX < 90f, "a pen lying down still reads as a finite tilt")
        val (uprightX, uprightY) = assertNotNull(penTilt(0.0, 1.0))
        assertTrue(kotlin.math.abs(uprightX) < 1e-3f && kotlin.math.abs(uprightY) < 1e-3f)
        assertNull(penTilt(Double.NaN, 0.0), "no reading, no tilt")
    }
}
