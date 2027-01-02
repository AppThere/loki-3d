package com.appthere.loki.l3d

import com.appthere.loki.kit.EngineClient
import com.appthere.loki.kit.EngineTransport
import com.appthere.loki.kit.NativeSession
import com.appthere.loki.kit.nativeSession
import com.appthere.loki.kit.oneCallAtATime
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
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

/**
 * One object of the scene, as `scene.objects` lists it; [triangles] for a mesh. Its place relative to its parent:
 * [translation], [rotation] in degrees about X, then Y, then Z, and [scale], each three numbers.
 */
data class SceneObject(
    val id: Long,
    val name: String,
    val kind: String,
    val parent: Long?,
    val triangles: Long? = null,
    val selected: Boolean = false,
    val translation: List<Double> = listOf(0.0, 0.0, 0.0),
    val rotation: List<Double> = listOf(0.0, 0.0, 0.0),
    val scale: List<Double> = listOf(1.0, 1.0, 1.0),
    /** The mesh's modifier stack, top to bottom; each runs over the result of the ones above it. */
    val modifiers: List<MeshModifier> = emptyList(),
)

/**
 * One modifier of a mesh's stack, as `modifier.list` gives it. A mirror copies the mesh across the planes through
 * its origin that [axes] turns on (X, Y, Z). An array repeats it [count] times, each copy shifted by [relative] times
 * the mesh's size plus [constant]. [merge] joins the pieces where they meet. A subdivision smooths it [level] times.
 * A solidify gives it a [thickness]; [offset] from -1 to 1 says which side of the surface the shell grows on, and [rim]
 * closes its open edges. A boolean cuts
 * the mesh [objectId] out of it, joins it or keeps what both fill, as [operation] says.
 */
data class MeshModifier(
    val type: String,
    val name: String,
    val enabled: Boolean = true,
    val axes: List<Boolean> = listOf(true, false, false),
    val merge: Boolean = true,
    val count: Long = 2,
    val relative: List<Double> = listOf(1.0, 0.0, 0.0),
    val constant: List<Double> = listOf(0.0, 0.0, 0.0),
    val level: Long = 0,
    val thickness: Double = 0.0,
    val offset: Double = -1.0,
    val rim: Boolean = true,
    val operation: String = "difference",
    val objectId: Long? = null,
)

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

/**
 * What the window shows of the engine: the scene's objects, the mode, and the commands that can't run now.
 * [active] is the object picked last, whose properties show; [undo] lists the steps undo would take back, the
 * next one last, and [redo] the steps redo would make again, the next one last.
 */
data class SceneState(
    val version: String = "",
    val mode: String = "object",
    val objects: List<SceneObject> = emptyList(),
    val disabled: Map<String, String> = emptyMap(),
    val active: Long? = null,
    val undo: List<String> = emptyList(),
    val redo: List<String> = emptyList(),
    /** In Edit mode, the kind of element a click picks: `vertex`, `edge` or `face`. */
    val elementKind: String = "vertex",
    /** In Edit mode, how many elements are selected. */
    val elementsSelected: Int = 0,
)

/** The engine calls the window makes. Calls block: run them off the UI thread, one at a time. */
class SceneClient(transport: EngineTransport) : EngineClient(transport) {
    fun read(): SceneState {
        val version = call("engine.version").jsonObject["version"].text()
        val mode = call("session.mode").jsonObject["mode"].text().ifEmpty { "object" }
        val objects = (call("scene.objects") as? JsonArray).orEmpty().mapNotNull { o ->
            val obj = o as? JsonObject ?: return@mapNotNull null
            val id = obj["id"]?.jsonPrimitive?.longOrNull ?: return@mapNotNull null
            val t = obj["transform"] as? JsonObject
            SceneObject(
                id, obj["name"].text(), obj["kind"].text(), obj["parent"]?.jsonPrimitive?.longOrNull, obj["triangles"]?.jsonPrimitive?.longOrNull,
                obj["selected"]?.jsonPrimitive?.booleanOrNull ?: false,
                translation = t?.get("translation").vec3(0.0),
                rotation = t?.get("rotation").vec3(0.0),
                scale = t?.get("scale").vec3(1.0),
                modifiers = (obj["modifiers"] as? JsonArray).orEmpty().mapNotNull { it.modifier() },
            )
        }
        val disabled = (commandState() as? JsonObject)?.get("disabled")?.let { it as? JsonObject }.orEmpty()
            .mapValues { it.value.text() }
        val active = (call("session.selection") as? JsonObject)?.get("active")?.let { it as? JsonPrimitive }?.longOrNull
        val history = call("session.history") as? JsonObject
        val edit = call("session.edit") as? JsonObject
        return SceneState(
            version, mode, objects, disabled, active, history?.get("undo").texts(), history?.get("redo").texts(),
            elementKind = edit?.get("kind").text().ifEmpty { "vertex" },
            elementsSelected = (edit?.get("selected") as? JsonArray)?.size ?: 0,
        )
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

private fun JsonElement?.long(): Long = (this as? JsonPrimitive)?.longOrNull ?: 0

private fun JsonElement?.double(): Double = (this as? JsonPrimitive)?.doubleOrNull ?: 0.0

/** Three numbers, or [fill] three times when the engine gave something else. */
private fun JsonElement?.vec3(fill: Double): List<Double> {
    val v = (this as? JsonArray)?.map { (it as? JsonPrimitive)?.doubleOrNull }
    return if (v != null && v.size == 3 && v.all { it != null && it.isFinite() }) v.map { it ?: fill } else listOf(fill, fill, fill)
}

private fun JsonElement.modifier(): MeshModifier? {
    val m = this as? JsonObject ?: return null
    val axes = (m["axes"] as? JsonArray)?.map { (it as? JsonPrimitive)?.booleanOrNull ?: false }
    return MeshModifier(
        type = m["type"].text().ifEmpty { return null },
        name = m["name"].text(),
        enabled = m["enabled"]?.jsonPrimitive?.booleanOrNull ?: true,
        axes = axes?.takeIf { it.size == 3 } ?: listOf(false, false, false),
        merge = m["merge"]?.jsonPrimitive?.booleanOrNull ?: false,
        count = m["count"]?.jsonPrimitive?.longOrNull ?: 1,
        relative = m["relative"].vec3(0.0),
        constant = m["constant"].vec3(0.0),
        level = m["level"]?.jsonPrimitive?.longOrNull ?: 0,
        thickness = m["thickness"]?.jsonPrimitive?.doubleOrNull ?: 0.0,
        offset = m["offset"]?.jsonPrimitive?.doubleOrNull ?: -1.0,
        rim = m["rim"]?.jsonPrimitive?.booleanOrNull ?: false,
        operation = m["operation"].text().ifEmpty { "difference" },
        objectId = (m["object"] as? JsonPrimitive)?.longOrNull,
    )
}

private fun JsonElement?.texts(): List<String> = (this as? JsonArray).orEmpty().map { it.text() }

private fun JsonElement?.text(): String = (this as? JsonPrimitive)?.contentOrNull ?: ""
