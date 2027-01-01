package com.appthere.loki.l3d

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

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
    fun modesThatAreNotBuiltComeWithAReason() {
        val engine = assertNotNull(openEngine(), "the engine library did not load")
        SceneClient(engine).use { c ->
            val state = c.read()
            assertTrue(state.disabled["mode.sculpt"].orEmpty().isNotEmpty())
            assertTrue("mode.object" !in state.disabled)
        }
    }
}
