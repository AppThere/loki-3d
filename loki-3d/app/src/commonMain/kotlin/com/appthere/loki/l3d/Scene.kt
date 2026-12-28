package com.appthere.loki.l3d

import com.appthere.loki.kit.EngineClient
import com.appthere.loki.kit.EngineTransport
import com.appthere.loki.kit.NativeSession
import com.appthere.loki.kit.nativeSession
import com.appthere.loki.kit.oneCallAtATime
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

const val APP_NAME = "Loki 3D"

/** The engine library the FFI crate builds (`libl3d_ffi.so`, `.dylib`, `l3d_ffi.dll`); null when it is missing. */
fun openEngine(): NativeSession? = runCatching { nativeSession("l3d_ffi").oneCallAtATime() }.getOrNull()

/** One object of the scene, as `scene.objects` lists it. */
data class SceneObject(val id: Long, val name: String, val kind: String, val parent: Long?)

/** What the window shows of the engine: the scene's objects, the mode, and the commands that can't run now. */
data class SceneState(
    val version: String = "",
    val mode: String = "object",
    val objects: List<SceneObject> = emptyList(),
    val disabled: Map<String, String> = emptyMap(),
)

/** The engine calls the window makes. Calls block: run them off the UI thread, one at a time. */
class SceneClient(transport: EngineTransport) : EngineClient(transport) {
    fun read(): SceneState {
        val version = call("engine.version").jsonObject["version"].text()
        val mode = call("session.mode").jsonObject["mode"].text().ifEmpty { "object" }
        val objects = (call("scene.objects") as? JsonArray).orEmpty().mapNotNull { o ->
            val obj = o as? JsonObject ?: return@mapNotNull null
            val id = obj["id"]?.jsonPrimitive?.longOrNull ?: return@mapNotNull null
            SceneObject(id, obj["name"].text(), obj["kind"].text(), obj["parent"]?.jsonPrimitive?.longOrNull)
        }
        val disabled = (commandState() as? JsonObject)?.get("disabled")?.let { it as? JsonObject }.orEmpty()
            .mapValues { it.value.text() }
        return SceneState(version, mode, objects, disabled)
    }
}

private fun JsonElement?.text(): String = (this as? kotlinx.serialization.json.JsonPrimitive)?.contentOrNull ?: ""
