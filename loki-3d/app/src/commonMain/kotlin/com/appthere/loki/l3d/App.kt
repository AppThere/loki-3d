package com.appthere.loki.l3d

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box as Anchor
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.appthere.loki.kit.CanvasWorkspace
import com.appthere.loki.kit.Chord
import com.appthere.loki.kit.CraftTheme
import com.appthere.loki.kit.DockPanel
import com.appthere.loki.kit.DocumentTab
import com.appthere.loki.kit.EngineTransport
import com.appthere.loki.kit.RailTool
import com.appthere.loki.kit.StatusBar
import com.appthere.loki.kit.ToolRail
import com.appthere.loki.kit.chordOf
import com.appthere.loki.kit.craftTypography
import com.appthere.loki.kit.isShortcutChord
import com.appthere.loki.kit.parseShortcuts
import com.appthere.loki.kit.tr
import com.appthere.loki.kit.trf
import com.composables.icons.lucide.Box
import com.composables.icons.lucide.Brush
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Globe
import com.composables.icons.lucide.Grid3x3
import com.composables.icons.lucide.Hand
import com.composables.icons.lucide.History
import com.composables.icons.lucide.Layers
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Maximize
import com.composables.icons.lucide.MousePointer2
import com.composables.icons.lucide.Move
import com.composables.icons.lucide.PenLine
import com.composables.icons.lucide.PersonStanding
import com.composables.icons.lucide.Plus
import com.composables.icons.lucide.Redo2
import com.composables.icons.lucide.Rotate3d
import com.composables.icons.lucide.Scaling
import com.composables.icons.lucide.Scissors
import com.composables.icons.lucide.Shapes
import com.composables.icons.lucide.SlidersHorizontal
import com.composables.icons.lucide.SquarePlus
import com.composables.icons.lucide.Trash2
import com.composables.icons.lucide.Undo2
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject

/**
 * The view's tools, each `view.tool` with its name: with move, turn or scale, the selection shows handles to drag.
 * The knife, shown in Edit mode only, draws a straight line across the view with the pen or mouse to cut the faces along.
 */
private val TOOLS = listOf(
    Triple("select", "Select", Lucide.MousePointer2),
    Triple("move", "Move", Lucide.Move),
    Triple("rotate", "Turn", Lucide.Rotate3d),
    Triple("scale", "Scale", Lucide.Scaling),
    Triple("knife", "Knife", Lucide.Scissors),
)

/** What a click picks in Edit mode, each with the command that chooses it and its label. */
private val ELEMENT_KINDS = listOf(
    Triple("vertex", "mesh.selectVertices", "Vertices"),
    Triple("edge", "mesh.selectEdges", "Edges"),
    Triple("face", "mesh.selectFaces", "Faces"),
)

/** The shapes a model starts from, each an Add › Mesh command, with its label. They are made as polygons. */
private val SHAPES = listOf(
    "object.addPlane" to "Plane",
    "object.addCube" to "Cube",
    "object.addCircle" to "Circle",
    "object.addUvSphere" to "UV sphere",
    "object.addIcoSphere" to "Ico sphere",
    "object.addCylinder" to "Cylinder",
    "object.addCone" to "Cone",
    "object.addTorus" to "Torus",
    "object.addGrid" to "Grid",
)

/** How the view draws meshes, each a `view.shading` value, with its label. */
private val SHADINGS = listOf(
    "solid" to "Solid",
    "wireframe" to "Wireframe",
    "edges" to "Edges",
    "xray" to "See-through",
)

/** The five modes, each a `mode.*` command in the engine. Object and Edit mode are built; the engine says why the rest are off. */
private val MODES = listOf(
    RailTool("mode.object", "Object mode", "", Lucide.MousePointer2),
    RailTool("mode.edit", "Edit mode", "", Lucide.Shapes),
    RailTool("mode.sculpt", "Sculpt mode", "", Lucide.Hand),
    RailTool("mode.paint", "Paint mode", "", Lucide.Brush),
    RailTool("mode.pose", "Pose mode", "", Lucide.PersonStanding),
)

/**
 * The Loki 3D window: the mode rail, the viewport, the outliner and the status bar, all through the engine's commands.
 * [engine] is null when the engine library is missing, and the window then says so instead of pretending to work;
 * [frames] draws the 3D view and takes its pointer input.
 */
@Composable
fun App(engine: EngineTransport?, frames: ViewFrames? = null) = CraftTheme(LightColors, DarkColors, craftTypography()) { _, _, dark ->
    val client = remember(engine) { engine?.let(::SceneClient) }
    var stats by remember { mutableStateOf(ViewStats()) }
    var state by remember { mutableStateOf(SceneState()) }
    var message by remember { mutableStateOf(if (engine == null) tr("The engine library is missing, so nothing can run. Build it with scripts/build-desktop.sh.") else "") }
    var isError by remember { mutableStateOf(engine == null) }
    var openPanel by remember { mutableStateOf<String?>("outliner") }
    var shortcuts by remember { mutableStateOf(emptyMap<Chord, String>()) }
    val scope = rememberCoroutineScope()

    // Every change goes through a command; the window then reads the engine again. [describe], when given, words
    // the message from what the command answered, in place of [done].
    fun run(command: String, params: Map<String, Any> = emptyMap(), done: String = "", describe: ((JsonElement) -> String)? = null) {
        val c = client ?: return
        scope.launch {
            val result = withContext(Dispatchers.Default) {
                runCatching {
                    val answer = c.execute(
                        command,
                        paramsJson(params),
                    )
                    c.read() to (describe?.invoke(answer) ?: done)
                }
            }
            result.onSuccess { (read, said) -> state = read; message = said; isError = false }
                .onFailure { message = it.message ?: tr("The engine refused that."); isError = true }
        }
    }

    // Runs [command] [times] times in a row, then reads the engine once: undo or redo to a step of the history.
    fun runTimes(command: String, times: Int, done: String) {
        val c = client ?: return
        if (times <= 0) return
        scope.launch {
            val result = withContext(Dispatchers.Default) { runCatching { repeat(times) { c.execute(command) } } }
            // A run that failed part way still leaves the scene at a step of the history: show which.
            withContext(Dispatchers.Default) { runCatching { c.read() } }.onSuccess { state = it }
            result.onSuccess { message = done; isError = false }
                .onFailure { message = it.message ?: tr("The engine refused that."); isError = true }
        }
    }

    // Reads the engine again without running anything: after a click in the view, which the engine turns into a
    // selection when it is next called.
    fun refresh() {
        val c = client ?: return
        scope.launch {
            withContext(Dispatchers.Default) { runCatching { c.read() } }.onSuccess { state = it }
        }
    }

    LaunchedEffect(client) {
        val c = client ?: return@LaunchedEffect
        withContext(Dispatchers.Default) { runCatching { c.read() } }
            .onSuccess { state = it }
            .onFailure { message = it.message ?: ""; isError = true }
        // The engine's own shortcuts for the commands that act on the whole window, wherever the focus is.
        withContext(Dispatchers.Default) { runCatching { parseShortcuts(c.commands()) } }
            .onSuccess { all -> shortcuts = all.filterValues { it in WINDOW_SHORTCUTS } }
    }

    fun undoLabel(): String = state.undo.lastOrNull()?.let { trf("Undo {step}", "step" to tr(it)) } ?: tr("Undo")
    fun redoLabel(): String = state.redo.lastOrNull()?.let { trf("Redo {step}", "step" to tr(it)) } ?: tr("Redo")
    fun undo() = run("edit.undo", done = state.undo.lastOrNull()?.let { trf("Undid {step}.", "step" to tr(it)) }.orEmpty())
    fun redo() = run("edit.redo", done = state.redo.lastOrNull()?.let { trf("Redid {step}.", "step" to tr(it)) }.orEmpty())

    val outliner = DockPanel("outliner", tr("Outliner"), Lucide.Layers) { modifier ->
        Outliner(state.objects, onSelect = { id -> if (id == null) run("object.selectNone") else run("object.select", mapOf("ids" to listOf(id))) }, modifier)
    }
    val properties = DockPanel("properties", tr("Properties"), Lucide.SlidersHorizontal) { modifier ->
        val active = state.objects.firstOrNull { it.id == state.active && it.selected }
        Properties(
            active, state.objects.count { it.selected }, run = { command, params -> run(command, params) }, modifier,
            meshes = state.objects.filter { it.kind == "mesh" },
        )
    }
    val history = DockPanel("history", tr("History"), Lucide.History) { modifier ->
        History(
            state.undo, state.redo,
            onUndo = { n -> runTimes("edit.undo", n, trf("Undid {count} steps.", "count" to n)) },
            onRedo = { n -> runTimes("edit.redo", n, trf("Redid {count} steps.", "count" to n)) },
            modifier,
        )
    }

    CanvasWorkspace(
        menuBar = {
            Row(Modifier.fillMaxWidth().height(40.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(APP_NAME, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                IconButton(onClick = { undo() }, enabled = client != null && "edit.undo" !in state.disabled) {
                    Icon(Lucide.Undo2, contentDescription = undoLabel(), modifier = Modifier.size(18.dp))
                }
                IconButton(onClick = { redo() }, enabled = client != null && "edit.redo" !in state.disabled) {
                    Icon(Lucide.Redo2, contentDescription = redoLabel(), modifier = Modifier.size(18.dp))
                }
                IconButton(onClick = { run("object.addEmpty", done = tr("Added an empty.")) }, enabled = client != null) {
                    Icon(Lucide.Plus, contentDescription = tr("Add empty"), modifier = Modifier.size(18.dp))
                }
                // The starting shapes, in a menu that opens under its button; each item is reached by Tab and arrow keys.
                Anchor {
                    var shapesOpen by remember { mutableStateOf(false) }
                    IconButton(onClick = { shapesOpen = true }, enabled = client != null) {
                        Icon(Lucide.SquarePlus, contentDescription = tr("Add mesh"), modifier = Modifier.size(18.dp))
                    }
                    DropdownMenu(expanded = shapesOpen, onDismissRequest = { shapesOpen = false }) {
                        for ((command, label) in SHAPES) {
                            DropdownMenuItem(
                                text = { Text(tr(label)) },
                                onClick = {
                                    shapesOpen = false
                                    run(command, done = trf("Added: {shape}.", "shape" to tr(label)))
                                },
                            )
                        }
                    }
                }
                IconButton(onClick = { run("object.addSphere", done = tr("Added a sphere.")) }, enabled = client != null) {
                    Icon(Lucide.Globe, contentDescription = tr("Add sphere"), modifier = Modifier.size(18.dp))
                }
                // A cube smoothed twice by OpenSubdiv: the subdivision surface, running on this device.
                IconButton(onClick = { run("object.addSmoothCube", done = tr("Added a smooth cube.")) }, enabled = client != null) {
                    Icon(Lucide.Box, contentDescription = tr("Add smooth cube"), modifier = Modifier.size(18.dp))
                }
                // The plan's test mesh: 1.3 million triangles, to check that the view still orbits smoothly.
                IconButton(
                    onClick = { run("object.addSphere", mapOf("detail" to 8, "name" to "Test sphere"), tr("Added a sphere of 1.3 million triangles.")) },
                    enabled = client != null,
                ) {
                    Icon(Lucide.Grid3x3, contentDescription = tr("Add test sphere of 1.3 million triangles"), modifier = Modifier.size(18.dp))
                }
                IconButton(onClick = { run("view.frameAll") }, enabled = client != null && "view.frameAll" !in state.disabled) {
                    Icon(Lucide.Maximize, contentDescription = tr("Frame all"), modifier = Modifier.size(18.dp))
                }
                IconToggleButton(
                    checked = stats.penTest,
                    onCheckedChange = { run("view.penTest", done = if (it) tr("Pen test on: draw with the pen to see its pressure and tilt.") else tr("Pen test off.")) },
                    enabled = client != null && "view.penTest" !in state.disabled,
                ) {
                    Icon(Lucide.PenLine, contentDescription = tr("Pen test"), modifier = Modifier.size(18.dp))
                }
                // Deletes the selection, picked in the view or the outliner.
                IconButton(
                    onClick = { run("object.delete", done = tr("Deleted the selection.")) },
                    enabled = client != null && state.objects.any { it.selected } && "object.delete" !in state.disabled,
                ) {
                    Icon(Lucide.Trash2, contentDescription = tr("Delete object"), modifier = Modifier.size(18.dp))
                }
            }
        },
        optionsBar = {
            Row(Modifier.fillMaxWidth().height(40.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                // In Edit mode, what a click picks. The kind on is marked with a tick as well as by colour, and reads
                // as selected to screen readers. The tools after them move the selected elements.
                if (state.mode == "edit") {
                    for ((kind, command, label) in ELEMENT_KINDS) {
                        val on = state.elementKind == kind
                        TextButton(
                            onClick = { run(command) },
                            enabled = client != null && command !in state.disabled,
                            modifier = Modifier.semantics { selected = on },
                        ) {
                            if (on) {
                                Icon(Lucide.Check, contentDescription = null, modifier = Modifier.size(14.dp).padding(end = 2.dp))
                            }
                            Text(tr(label))
                        }
                    }
                    // Pulls the selected faces out into new ones, which stay selected for the handles to drag further.
                    TextButton(
                        onClick = { run("mesh.extrude", done = tr("Extruded the selected faces.")) },
                        enabled = client != null && "mesh.extrude" !in state.disabled,
                    ) {
                        Text(tr("Extrude"))
                    }
                    // Shrinks a face inside the selected faces' outline, with a rim around it, and selects the new face.
                    TextButton(
                        onClick = { run("mesh.inset", done = tr("Inset the selected faces.")) },
                        enabled = client != null && "mesh.inset" !in state.disabled,
                    ) {
                        Text(tr("Inset"))
                    }
                    // Cuts the ring of four-sided faces across the one selected edge in two, and selects the new ring.
                    TextButton(
                        onClick = { run("mesh.loopCut", done = tr("Cut a ring across the selected edge.")) },
                        enabled = client != null && "mesh.loopCut" !in state.disabled,
                    ) {
                        Text(tr("Loop Cut"))
                    }
                    // Cuts off the selected edges with a narrow slanted face each, and selects the new faces.
                    TextButton(
                        onClick = { run("mesh.bevel", done = tr("Bevelled the selected edges.")) },
                        enabled = client != null && "mesh.bevel" !in state.disabled,
                    ) {
                        Text(tr("Bevel"))
                    }
                    // Joins two loops of border edges with a band of faces, or turns two selected faces into a tunnel.
                    TextButton(
                        onClick = { run("mesh.bridge", done = tr("Joined the selected loops with a band of faces.")) },
                        enabled = client != null && "mesh.bridge" !in state.disabled,
                    ) {
                        Text(tr("Bridge"))
                    }
                    // Merges the selected vertices into one at their centre.
                    TextButton(
                        onClick = { run("mesh.mergeAtCentre", done = tr("Merged the selected vertices at their centre.")) },
                        enabled = client != null && "mesh.mergeAtCentre" !in state.disabled,
                    ) {
                        Text(tr("Merge at Centre"))
                    }
                    // Welds vertices within a millimetre of each other: the selected ones, or all of them when nothing is selected.
                    TextButton(
                        onClick = { run("mesh.mergeByDistance", done = tr("Merged the vertices within a millimetre of each other.")) },
                        enabled = client != null && "mesh.mergeByDistance" !in state.disabled,
                    ) {
                        Text(tr("Merge by Distance"))
                    }
                    // Marks the selected edges as UV seams, where an unwrap cuts the surface open, or clears them.
                    TextButton(
                        onClick = { run("mesh.markSeam", done = tr("Marked the selected edges as seams.")) },
                        enabled = client != null && "mesh.markSeam" !in state.disabled,
                    ) {
                        Text(tr("Mark Seam"))
                    }
                    TextButton(
                        onClick = { run("mesh.clearSeam", done = tr("Cleared the seams from the selected edges.")) },
                        enabled = client != null && "mesh.clearSeam" !in state.disabled,
                    ) {
                        Text(tr("Clear Seam"))
                    }
                    // Lays every face out on the texture, cut open along the seams, and says how many pieces it made.
                    TextButton(
                        onClick = { run("mesh.unwrap", describe = ::unwrapMessage) },
                        enabled = client != null && "mesh.unwrap" !in state.disabled,
                    ) {
                        Text(tr("Unwrap"))
                    }
                }
                for ((name, label, icon) in TOOLS) {
                    if (name == "knife" && state.mode != "edit") continue
                    IconToggleButton(
                        checked = stats.tool == name,
                        onCheckedChange = { run("view.tool", mapOf("tool" to name)) },
                        enabled = client != null && "view.tool" !in state.disabled,
                    ) {
                        Icon(icon, contentDescription = tr(label), modifier = Modifier.size(18.dp))
                    }
                }
                Spacer(Modifier.weight(1f))
                // The shading on is marked with a tick as well as by colour, and reads as selected to screen readers.
                for ((name, label) in SHADINGS) {
                    val on = stats.shading == name
                    TextButton(
                        onClick = { run("view.shading", mapOf("shading" to name)) },
                        enabled = client != null && "view.shading" !in state.disabled,
                        modifier = Modifier.semantics { selected = on },
                    ) {
                        if (on) {
                            Icon(Lucide.Check, contentDescription = null, modifier = Modifier.size(14.dp).padding(end = 2.dp))
                        }
                        Text(tr(label))
                    }
                }
            }
        },
        tools = { vertical ->
            ToolRail(MODES.map { RailTool(it.id, tr(it.label), it.shortcut, it.icon) }, "mode.${state.mode}", vertical, onPick = { tool ->
                val reason = state.disabled[tool.id]
                if (reason != null) {
                    message = reason
                    isError = true
                } else {
                    run(tool.id)
                }
            })
        },
        document = { DocumentTab(tr("Untitled scene"), dirty = state.objects.isNotEmpty()) },
        canvas = { modifier ->
            SceneView(
                client,
                frames,
                if (dark) DarkView else LightView,
                runCommand = { command, params -> run(command, params) },
                onStats = { stats = it },
                onRelease = { refresh() },
                modifier = modifier,
            )
        },
        panels = listOf(outliner, properties, history),
        panelGroups = listOf(listOf("outliner", "properties", "history")),
        openPanel = openPanel,
        onOpenPanel = { openPanel = it },
        statusBar = {
            val segments = buildList {
                if (state.version.isNotEmpty()) add(trf("Engine {version}", "version" to state.version))
                add(trf("{mode} mode", "mode" to state.mode.replaceFirstChar { it.uppercase() }))
                add(trf("{count} objects", "count" to state.objects.size))
                if (stats.triangles > 0) add(trf("{count} triangles", "count" to stats.triangles))
                if (stats.frames > 0) add(trf("{ms} ms a frame, {fps} fps", "ms" to oneDecimal(stats.frameMs), "fps" to stats.fps.roundToInt()))
                if (stats.penSeen) {
                    add(
                        trf(
                            "Pen: pressure {pressure}, tilt {x}° by {y}°, {rate} Hz",
                            "pressure" to oneDecimal(stats.pressure * 100) + "%",
                            "x" to stats.tiltX.roundToInt(),
                            "y" to stats.tiltY.roundToInt(),
                            "rate" to stats.penRateHz.roundToInt(),
                        ),
                    )
                }
            }
            StatusBar(segments, message, isError)
        },
        modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).onKeyEvent { e ->
            // Keys a focused field or the 3D view didn't take: undo, redo and selecting, by the engine's shortcuts.
            val id = chordOf(e)?.takeIf { isShortcutChord(it) }?.let { shortcuts[it] } ?: return@onKeyEvent false
            if (client == null || id in state.disabled) return@onKeyEvent false
            when (id) {
                "edit.undo" -> undo()
                "edit.redo" -> redo()
                else -> run(id)
            }
            true
        },
    )
}

/** The engine commands whose shortcuts work anywhere in the window: none needs an object or a file named. */
private val WINDOW_SHORTCUTS = setOf("edit.undo", "edit.redo", "object.selectAll", "object.selectNone")

/** [v] with one decimal place, the same on every platform. */
private fun oneDecimal(v: Double): String {
    val tenths = (v * 10).roundToInt()
    return "${tenths / 10}.${kotlin.math.abs(tenths % 10)}"
}

/** A command's params as JSON: numbers, yes or no, lists and maps of those, and anything else as text. */
internal fun paramsJson(params: Map<String, Any>): JsonObject = buildJsonObject { params.forEach { (k, v) -> put(k, jsonOf(v)) } }

private fun jsonOf(v: Any?): JsonElement = when (v) {
    null -> JsonNull
    is Number -> JsonPrimitive(v)
    is Boolean -> JsonPrimitive(v)
    is List<*> -> JsonArray(v.map(::jsonOf))
    is Map<*, *> -> JsonObject(v.entries.associate { (k, value) -> k.toString() to jsonOf(value) })
    else -> JsonPrimitive(v.toString())
}
