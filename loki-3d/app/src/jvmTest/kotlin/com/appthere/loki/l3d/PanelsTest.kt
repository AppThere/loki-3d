package com.appthere.loki.l3d

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

class PanelsTest {
    private fun obj(id: Long, parent: Long? = null) = SceneObject(id, "o$id", "empty", parent)

    @Test
    fun childrenShowUnderTheirParentsOneLevelIn() {
        // The child is listed before its parent, as a file may list them.
        val rows = treeOrder(listOf(obj(3, parent = 1), obj(1), obj(2)))
        val order = rows.map { it.first.id }
        assertTrue(order.indexOf(3) == order.indexOf(1) + 1, "the child follows its parent: $order")
        val depth = rows.associate { it.first.id to it.second }
        assertTrue(depth.getValue(3) > depth.getValue(1))
        assertEquals(depth.getValue(1), depth.getValue(2), "top-level objects share a level")
    }

    @Test
    fun noObjectIsHiddenByAMissingOrLoopingParent() {
        val objects = listOf(obj(1, parent = 2), obj(2, parent = 1), obj(3, parent = 99), obj(4, parent = 4))
        assertEquals(objects.map { it.id }.toSet(), treeOrder(objects).map { it.first.id }.toSet())
        assertEquals(objects.size, treeOrder(objects).size, "each object shows once")
    }

    @Test
    fun anUnwrapSaysWhenAPieceIsLeftFoldedOver() {
        val cut = unwrapMessage(buildJsonObject { put("charts", 6); put("closed", 0) })
        val closed = unwrapMessage(buildJsonObject { put("charts", 1); put("closed", 1) })
        assertTrue("6" in cut, cut)
        assertFalse("folded" in cut, "nothing is folded when every piece opens: $cut")
        assertTrue("folded" in closed && "seam" in closed, "a piece with no seam is reported: $closed")
        assertTrue(unwrapMessage(JsonPrimitive("odd")).isNotEmpty(), "an answer without counts still says something")
    }
}
