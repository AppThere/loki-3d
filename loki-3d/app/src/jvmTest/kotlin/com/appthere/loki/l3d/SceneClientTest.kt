package com.appthere.loki.l3d

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray

// Drives the real engine (target/release/libl3d_ffi, rebuilt before the tests), so the window's reading of the
// engine's replies breaks here when the engine's JSON changes.
class SceneClientTest {
    @Test
    fun addingAndDeletingShowsInTheScene() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addEmpty")
            val added = c.read().objects
            assertEquals(1, added.size)
            c.execute("object.delete", buildJsonObject { put("id", added.first().id) })
            assertTrue(c.read().objects.isEmpty())
        }
    }

    @Test
    fun theSelectionShowsInTheScene() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addEmpty")
            assertTrue(c.read().objects.single().selected, "a new object is selected")
            c.execute("object.selectNone")
            assertTrue(c.read().objects.none { it.selected })
        }
    }

    @Test
    fun aChangedPlaceShowsAndUndoingItPutsItBack() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addEmpty")
            val added = c.read()
            val id = added.objects.single().id
            assertEquals(id, added.active, "the new object is the one whose properties show")
            c.execute("object.setTransform", buildJsonObject { put("id", id); putJsonArray("translation") { add(1.0); add(2.0); add(3.0) } })
            val moved = c.read()
            assertEquals(listOf(1.0, 2.0, 3.0), moved.objects.single().translation)
            assertTrue(moved.undo.size > added.undo.size, "the change is a step to undo")
            c.execute("edit.undo")
            val undone = c.read()
            assertEquals(added.objects.single().translation, undone.objects.single().translation)
            assertEquals(added.undo, undone.undo)
            assertTrue(undone.redo.isNotEmpty(), "the undone change can be made again")
        }
    }

    @Test
    fun modesThatAreNotBuiltComeWithAReason() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            val state = c.read()
            assertTrue(state.disabled["mode.sculpt"].orEmpty().isNotEmpty())
            assertTrue("mode.object" !in state.disabled)
        }
    }

    @Test
    fun aModifierShowsWithItsSettingsAndChangesWhatIsDrawn() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addCube")
            val cube = c.read().objects.single()
            assertTrue(cube.modifiers.isEmpty())
            c.execute("modifier.add", paramsJson(mapOf("id" to cube.id, "type" to "mirror", "settings" to mapOf("axes" to listOf(false, true, false)))))
            val mirrored = c.read().objects.single()
            val mirror = mirrored.modifiers.single()
            assertEquals("mirror", mirror.type)
            assertEquals(listOf(false, true, false), mirror.axes, "the settings sent as a nested map arrive")
            assertTrue((mirrored.triangles ?: 0) > (cube.triangles ?: 0), "the mirrored copy is drawn")
        }
    }

    @Test
    fun anArrayShowsItsCountAndRepeatsTheMesh() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addCube")
            val cube = c.read().objects.single()
            c.execute("modifier.add", paramsJson(mapOf("id" to cube.id, "type" to "array", "settings" to mapOf("count" to 3, "relative" to listOf(0.0, 1.0, 0.0)))))
            val array = c.read().objects.single().modifiers.single()
            assertEquals(3L, array.count)
            assertEquals(listOf(0.0, 1.0, 0.0), array.relative)
            assertEquals((cube.triangles ?: 0) * 3, c.read().objects.single().triangles)
        }
    }

    @Test
    fun aSubdivisionShowsItsLevelAndDrawsMoreTriangles() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addCube")
            val cube = c.read().objects.single()
            c.execute("modifier.add", paramsJson(mapOf("id" to cube.id, "type" to "subdivision", "settings" to mapOf("level" to 1))))
            val smooth = c.read().objects.single()
            assertEquals(1L, smooth.modifiers.single().level)
            assertTrue((smooth.triangles ?: 0) > (cube.triangles ?: 0), "the smoothed cube has more triangles")
        }
    }

    @Test
    fun aBooleanNamesItsOtherMeshAndCutsWithIt() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addCube")
            c.execute("object.addCube")
            val (body, cutter) = c.read().objects
            c.execute("object.move", paramsJson(mapOf("ids" to listOf(cutter.id), "by" to listOf(1.0, 1.0, 1.0))))
            c.execute("modifier.add", paramsJson(mapOf("id" to body.id, "type" to "boolean", "settings" to mapOf("object" to cutter.id))))
            val cut = c.read().objects.first { it.id == body.id }
            assertEquals(cutter.id, cut.modifiers.single().objectId)
            assertEquals("difference", cut.modifiers.single().operation)
            assertTrue((cut.triangles ?: 0) > (body.triangles ?: 0), "the cut corner adds faces")
        }
    }

    @Test
    fun aSolidifiedPlaneShowsItsThicknessAndDrawsBothSidesAndARim() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            c.execute("object.addPlane")
            val plane = c.read().objects.single()
            c.execute("modifier.add", paramsJson(mapOf("id" to plane.id, "type" to "solidify", "settings" to mapOf("thickness" to 0.25))))
            val slab = c.read().objects.single().modifiers.single()
            assertTrue(slab.thickness > 0.2 && slab.rim, "the panel sees the thickness and the rim")
            assertTrue((c.read().objects.single().triangles ?: 0) > 2 * (plane.triangles ?: 0), "two sides and a rim")
        }
    }
}
