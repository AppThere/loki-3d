package com.appthere.loki.l3d

import com.appthere.loki.kit.EngineClient
import com.appthere.loki.kit.EngineTransport
import com.appthere.loki.kit.NativeSession
import com.appthere.loki.kit.nativeSession
import com.appthere.loki.kit.oneCallAtATime
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

const val APP_NAME = "Loki 3D"

/** The engine library the FFI crate builds (`libl3d_ffi.so`, `.dylib`, `l3d_ffi.dll`); null when it is missing. */
fun openEngine(): NativeSession? = runCatching { nativeSession("l3d_ffi").oneCallAtATime() }.getOrNull()

/** One object of the scene, as `scene.objects` lists it; [triangles] for a mesh. */
data class SceneObject(val id: Long, val name: String, val kind: String, val parent: Long?, val triangles: Long? = null, val selected: Boolean = false)

/** What `viewport.stats` says about a 3D view. */
data class ViewStats(
    val frames: Long = 0,
    val frameMs: Double = 0.0,
    val triangles: Long = 0,
    val gpu: String = "",
    val error: String = "",
    val penTest: Boolean = false,
    /** What a drag in the view does: `select`, or `move`, `rotate` or `scale` with the selection's handles. */
    val tool: String = "select",
    /** How the view draws meshes: `solid`, `wireframe`, `edges` or `xray`. */
    val shading: String = "solid",
    val penSeen: Boolean = false,
    val pressure: Double = 0.0,
    val tiltX: Double = 0.0,
    val tiltY: Double = 0.0,
    val penRateHz: Double = 0.0,
    /** Frames a second over the last half second, worked out by the window. */
    val fps: Double = 0.0,
)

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
            SceneObject(
                id, obj["name"].text(), obj["kind"].text(), obj["parent"]?.jsonPrimitive?.longOrNull, obj["triangles"]?.jsonPrimitive?.longOrNull,
                obj["selected"]?.jsonPrimitive?.booleanOrNull ?: false,
            )
        }
        val disabled = (commandState() as? JsonObject)?.get("disabled")?.let { it as? JsonObject }.orEmpty()
            .mapValues { it.value.text() }
        return SceneState(version, mode, objects, disabled)
    }

    /** Opens a 3D view [width] × [height] pixels at [scale] pixels a point, in the theme's [style]; answers its id. */
    fun attachView(width: Int, height: Int, scale: Float, style: JsonObject): Long =
        call("viewport.attach", buildJsonObject { put("width", width); put("height", height); put("scale", scale); put("style", style) })
            .jsonObject["viewport"]?.jsonPrimitive?.longOrNull ?: error("the engine gave the 3D view no id")

    fun resizeView(view: Long, width: Int, height: Int, scale: Float) {
        call("viewport.resize", buildJsonObject { put("viewport", view); put("width", width); put("height", height); put("scale", scale) })
    }

    fun styleView(view: Long, style: JsonObject) {
        call("viewport.style", buildJsonObject { put("viewport", view); put("style", style) })
    }

    fun detachView(view: Long) {
        call("viewport.detach", buildJsonObject { put("viewport", view) })
    }

    fun viewStats(view: Long): ViewStats {
        val o = call("viewport.stats", buildJsonObject { put("viewport", view) }).jsonObject
        val pen = o["pen"] as? JsonObject
        return ViewStats(
            frames = o["frames"].long(),
            frameMs = o["frame_ms"].double(),
            triangles = o["triangles"].long(),
            gpu = o["gpu"].text(),
            error = o["error"].text(),
            penTest = o["pen_test"]?.jsonPrimitive?.booleanOrNull ?: false,
            tool = o["tool"]?.jsonPrimitive?.contentOrNull ?: "select",
            shading = o["shading"]?.jsonPrimitive?.contentOrNull ?: "solid",
            penSeen = pen?.get("seen")?.jsonPrimitive?.booleanOrNull ?: false,
            pressure = pen?.get("pressure").double(),
            tiltX = pen?.get("tilt_x").double(),
            tiltY = pen?.get("tilt_y").double(),
            penRateHz = pen?.get("rate_hz").double(),
        )
    }
}

private fun JsonElement?.long(): Long = (this as? kotlinx.serialization.json.JsonPrimitive)?.longOrNull ?: 0

private fun JsonElement?.double(): Double = (this as? kotlinx.serialization.json.JsonPrimitive)?.doubleOrNull ?: 0.0

private fun JsonElement?.text(): String = (this as? kotlinx.serialization.json.JsonPrimitive)?.contentOrNull ?: ""
