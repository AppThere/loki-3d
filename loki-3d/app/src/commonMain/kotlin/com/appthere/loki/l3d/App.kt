package com.appthere.loki.l3d

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.appthere.loki.kit.CanvasWorkspace
import com.appthere.loki.kit.CraftTheme
import com.appthere.loki.kit.DockPanel
import com.appthere.loki.kit.DocumentTab
import com.appthere.loki.kit.EngineTransport
import com.appthere.loki.kit.RailTool
import com.appthere.loki.kit.StatusBar
import com.appthere.loki.kit.ToolRail
import com.appthere.loki.kit.craftTypography
import com.appthere.loki.kit.tr
import com.appthere.loki.kit.trf
import com.composables.icons.lucide.Brush
import com.composables.icons.lucide.Hand
import com.composables.icons.lucide.Layers
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.MousePointer2
import com.composables.icons.lucide.PersonStanding
import com.composables.icons.lucide.Plus
import com.composables.icons.lucide.Shapes
import com.composables.icons.lucide.Trash2
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** The five modes, each a `mode.*` command in the engine. Only Object mode is built; the engine says why the rest are off. */
private val MODES = listOf(
    RailTool("mode.object", "Object mode", "", Lucide.MousePointer2),
    RailTool("mode.edit", "Edit mode", "", Lucide.Shapes),
    RailTool("mode.sculpt", "Sculpt mode", "", Lucide.Hand),
    RailTool("mode.paint", "Paint mode", "", Lucide.Brush),
    RailTool("mode.pose", "Pose mode", "", Lucide.PersonStanding),
)

/**
 * The Loki 3D window: the mode rail, the viewport, the outliner and the status bar, all through the engine's commands.
 * The viewport is a placeholder until the wgpu view lands (the plan's phase 0). [engine] is null when the engine
 * library is missing, and the window then says so instead of pretending to work.
 */
@Composable
fun App(engine: EngineTransport?) = CraftTheme(LightColors, DarkColors, craftTypography()) { _, _, _ ->
    val client = remember(engine) { engine?.let(::SceneClient) }
    var state by remember { mutableStateOf(SceneState()) }
    var message by remember { mutableStateOf(if (engine == null) tr("The engine library is missing, so nothing can run. Build it with scripts/build-desktop.sh.") else "") }
    var isError by remember { mutableStateOf(engine == null) }
    var selected by remember { mutableStateOf<Long?>(null) }
    var openPanel by remember { mutableStateOf<String?>("outliner") }
    val scope = rememberCoroutineScope()

    // Every change goes through a command; the window then reads the engine again.
    fun run(command: String, params: Map<String, Any> = emptyMap(), done: String = "") {
        val c = client ?: return
        scope.launch {
            val result = withContext(Dispatchers.Default) {
                runCatching {
                    c.execute(command, buildJsonObject { params.forEach { (k, v) -> if (v is Number) put(k, v) else put(k, v.toString()) } })
                    c.read()
                }
            }
            result.onSuccess { state = it; message = done; isError = false }
                .onFailure { message = it.message ?: tr("The engine refused that."); isError = true }
        }
    }

    LaunchedEffect(client) {
        val c = client ?: return@LaunchedEffect
        withContext(Dispatchers.Default) { runCatching { c.read() } }
            .onSuccess { state = it }
            .onFailure { message = it.message ?: ""; isError = true }
    }

    val outliner = DockPanel("outliner", tr("Outliner"), Lucide.Layers) { modifier ->
        Outliner(state.objects, selected, onSelect = { selected = it }, modifier)
    }

    CanvasWorkspace(
        menuBar = {
            Row(Modifier.fillMaxWidth().height(40.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(APP_NAME, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                IconButton(onClick = { run("object.addEmpty", done = tr("Added an empty.")) }, enabled = client != null) {
                    Icon(Lucide.Plus, contentDescription = tr("Add empty"), modifier = Modifier.size(18.dp))
                }
                val target = selected
                IconButton(
                    onClick = { if (target != null) run("object.delete", mapOf("id" to target), tr("Deleted the object.")).also { selected = null } },
                    enabled = client != null && target != null,
                ) {
                    Icon(Lucide.Trash2, contentDescription = tr("Delete object"), modifier = Modifier.size(18.dp))
                }
            }
        },
        optionsBar = {},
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
        canvas = { modifier -> Viewport(modifier) },
        panels = listOf(outliner),
        openPanel = openPanel,
        onOpenPanel = { openPanel = it },
        statusBar = {
            val segments = buildList {
                if (state.version.isNotEmpty()) add(trf("Engine {version}", "version" to state.version))
                add(trf("{mode} mode", "mode" to state.mode.replaceFirstChar { it.uppercase() }))
                add(trf("{count} objects", "count" to state.objects.size))
            }
            StatusBar(segments, message, isError)
        },
        modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background),
    )
}

/** The 3D view's place. Until the wgpu viewport lands it says so, rather than drawing something that looks like a scene. */
@Composable
private fun Viewport(modifier: Modifier) {
    val text = tr("The 3D view isn't built yet. It comes next, in phase 0 of the plan.")
    Box(
        modifier.fillMaxSize().background(MaterialTheme.colorScheme.surfaceContainerLowest).semantics { contentDescription = text },
        contentAlignment = Alignment.Center,
    ) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center, modifier = Modifier.widthIn(max = 360.dp).padding(16.dp))
    }
}

/** The scene's objects, one row each; a row selects its object for Delete. */
@Composable
private fun Outliner(objects: List<SceneObject>, selected: Long?, onSelect: (Long?) -> Unit, modifier: Modifier) {
    if (objects.isEmpty()) {
        Column(modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.Top) {
            Text(tr("The scene is empty. Add an empty with the plus button."), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
        }
        return
    }
    LazyColumn(modifier.fillMaxSize()) {
        items(objects, key = { it.id }) { o ->
            val isSelected = o.id == selected
            Row(
                Modifier.fillMaxWidth()
                    .background(if (isSelected) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface)
                    .clickable { onSelect(if (isSelected) null else o.id) }
                    .semantics { this.selected = isSelected }
                    .padding(horizontal = 12.dp, vertical = 8.dp),
            ) {
                Text(o.name, style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
}
