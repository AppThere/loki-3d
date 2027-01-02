package com.appthere.loki.l3d

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.appthere.loki.kit.formatNumber
import com.appthere.loki.kit.tr
import com.appthere.loki.kit.trf
import com.appthere.loki.kit.trn
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Lucide
import kotlin.math.abs
import kotlin.math.roundToLong
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.intOrNull

// The dock's panels: the scene's objects as a tree, the picked object's properties, and the undo history. Each
// change is an engine command, so the CLI and agents can make every change these panels make.

/**
 * [objects] in the order the tree shows them, each with its depth: every object under its parent, in the scene's
 * order. An object whose parent is missing, or whose parents loop, shows at the top, so none is ever hidden.
 */
/**
 * What an unwrap did, from what `mesh.unwrap` answered: how many pieces it laid out, and, when some close up with no
 * seam to open them, that those come out folded over and seams would open them.
 */
internal fun unwrapMessage(answer: JsonElement): String {
    val fields = answer as? JsonObject
    val count = { name: String -> (fields?.get(name) as? JsonPrimitive)?.intOrNull ?: 0 }
    val (charts, closed) = count("charts") to count("closed")
    val laid = trn(charts, "Unwrapped the mesh into {n} piece.", "Unwrapped the mesh into {n} pieces.")
    if (closed == 0) return laid
    return laid + " " + trn(closed, "{n} piece closes up with no seam, so it lies folded over: mark seams to open it.", "{n} pieces close up with no seam, so they lie folded over: mark seams to open them.")
}

internal fun treeOrder(objects: List<SceneObject>): List<Pair<SceneObject, Int>> {
    val ids = objects.mapTo(HashSet()) { it.id }
    val children = objects.groupBy { o -> o.parent?.takeIf { it in ids && it != o.id } }
    val out = ArrayList<Pair<SceneObject, Int>>(objects.size)
    val seen = HashSet<Long>()
    fun walk(o: SceneObject, depth: Int) {
        if (!seen.add(o.id)) return
        out.add(o to depth)
        children[o.id].orEmpty().forEach { walk(it, depth + 1) }
    }
    children[null].orEmpty().forEach { walk(it, 0) }
    // What is left sits in a loop of parents: show it at the top rather than not at all.
    objects.filter { it.id !in seen }.forEach { walk(it, 0) }
    return out
}

/** The scene's objects, one row each under its parent; a row selects its object. */
@Composable
internal fun Outliner(objects: List<SceneObject>, onSelect: (Long?) -> Unit, modifier: Modifier) {
    if (objects.isEmpty()) {
        Column(modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.Top) {
            Text(tr("The scene is empty. Add a sphere or an empty with the buttons above."), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
        }
        return
    }
    val rows = treeOrder(objects)
    val selectedCount = objects.count { it.selected }
    LazyColumn(modifier.fillMaxSize()) {
        items(rows, key = { it.first.id }) { (o, depth) ->
            val isSelected = o.selected
            Row(
                Modifier.fillMaxWidth()
                    .background(if (isSelected) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface)
                    // A selected row clicked on its own clears the selection; otherwise the row becomes the selection.
                    .clickable(onClickLabel = tr("Select")) { onSelect(if (isSelected && selectedCount == 1) null else o.id) }
                    .semantics { this.selected = isSelected }
                    .padding(start = 12.dp + 16.dp * depth.coerceAtMost(MAX_INDENT), end = 12.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(o.name, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
                // Selected rows carry a tick too, so the selection never shows by colour alone.
                if (isSelected) Icon(Lucide.Check, contentDescription = null, modifier = Modifier.size(16.dp))
            }
        }
    }
}

/** Deeper levels than this stay at this indent, so a deep tree still fits the dock. */
private const val MAX_INDENT = 6

/**
 * The [active] object's name and place relative to its parent. A field changes the object when it is let go or
 * Done is pressed, one undo step each; a value the engine refuses (a scale of 0) shows in the status bar.
 */
@Composable
internal fun Properties(
    active: SceneObject?,
    selectedCount: Int,
    run: (String, Map<String, Any>) -> Unit,
    modifier: Modifier,
    meshes: List<SceneObject> = emptyList(),
) {
    if (active == null) {
        Column(modifier.fillMaxSize().padding(12.dp)) {
            Text(tr("Select an object to see its name and place."), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
        }
        return
    }
    Column(modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (selectedCount > 1) {
            Text(
                trf("{count} objects are selected; these are the one picked last.", "count" to selectedCount),
                color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall,
            )
        }
        NameField(active) { run("object.rename", mapOf("id" to active.id, "name" to it)) }
        Text(
            active.triangles?.let { trf("{kind}, {count} triangles", "kind" to kindName(active.kind), "count" to it) } ?: kindName(active.kind),
            color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall,
        )
        Vec3Fields(active.id, tr("Position"), active.translation, "") { run("object.setTransform", mapOf("id" to active.id, "translation" to it)) }
        Vec3Fields(active.id, tr("Rotation"), active.rotation, "°") { run("object.setTransform", mapOf("id" to active.id, "rotation" to it)) }
        Vec3Fields(active.id, tr("Scale"), active.scale, "") { run("object.setTransform", mapOf("id" to active.id, "scale" to it)) }
        if (active.kind == "mesh") Modifiers(active, meshes.filter { it.id != active.id }, run)
    }
}

/**
 * The mesh's modifier stack, top to bottom. Each change is one `modifier.*` command and one undo step; the mesh's
 * polygons stay as they are, and the views show what the stack makes of them.
 */
@Composable
private fun Modifiers(o: SceneObject, others: List<SceneObject>, run: (String, Map<String, Any>) -> Unit) {
    Text(tr("Modifiers"), style = MaterialTheme.typography.labelLarge)
    if (o.modifiers.isEmpty()) {
        Text(
            tr("None yet. A modifier changes the shape the views show and the exports write, and leaves the mesh itself as it is."),
            color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall,
        )
    }
    o.modifiers.forEachIndexed { i, m ->
        val set = { settings: Map<String, Any> -> run("modifier.set", mapOf("id" to o.id, "index" to i, "settings" to settings)) }
        Column(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant).padding(8.dp)) {
            Text(
                if (m.enabled) m.name else trf("{name} (off)", "name" to m.name),
                style = MaterialTheme.typography.titleSmall,
                fontStyle = if (m.enabled) FontStyle.Normal else FontStyle.Italic,
            )
            CheckRow(tr("On"), m.enabled) { set(mapOf("enabled" to it)) }
            if (m.type == "mirror") {
                Text(tr("Mirror across"), style = MaterialTheme.typography.bodySmall)
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    listOf("X", "Y", "Z").forEachIndexed { a, axis ->
                        CheckRow(axis, m.axes[a], trf("Mirror across {axis}", "axis" to axis)) {
                            set(mapOf("axes" to m.axes.toMutableList().also { list -> list[a] = it }))
                        }
                    }
                }
                CheckRow(tr("Join the halves where they meet"), m.merge) { set(mapOf("merge" to it)) }
            }
            if (m.type == "array") {
                NumberField(o.id * 1000 + i, tr("Count"), tr("Count of pieces"), m.count.toDouble(), "", Modifier.fillMaxWidth()) {
                    set(mapOf("count" to it.roundToLong()))
                }
                Vec3Fields(o.id * 1000 + i, tr("Shift by size"), m.relative, "") { set(mapOf("relative" to it)) }
                Vec3Fields(o.id * 1000 + i, tr("Shift by distance"), m.constant, "") { set(mapOf("constant" to it)) }
                CheckRow(tr("Join copies where they meet"), m.merge) { set(mapOf("merge" to it)) }
            }
            if (m.type == "subdivision") {
                NumberField(o.id * 1000 + i, tr("Level"), tr("Level of smoothing, 0 to 6"), m.level.toDouble(), "", Modifier.fillMaxWidth()) {
                    set(mapOf("level" to it.roundToLong()))
                }
            }
            if (m.type == "solidify") {
                NumberField(o.id * 1000 + i, tr("Thickness"), tr("Thickness"), m.thickness, "", Modifier.fillMaxWidth()) {
                    set(mapOf("thickness" to it))
                }
                NumberField(o.id * 1000 + i + 500, tr("Side"), tr("Side, -1 inward to 1 outward"), m.offset, "", Modifier.fillMaxWidth()) {
                    set(mapOf("offset" to it.coerceIn(-1.0, 1.0)))
                }
                CheckRow(tr("Close the open edges"), m.rim) { set(mapOf("rim" to it)) }
            }
            if (m.type == "boolean") {
                Text(tr("Keep"), style = MaterialTheme.typography.bodySmall)
                listOf("difference" to tr("The mesh with the other cut out"), "union" to tr("Both joined"), "intersect" to tr("Only what both fill"))
                    .forEach { (operation, label) -> ChoiceRow(label, m.operation == operation) { set(mapOf("operation" to operation)) } }
                Text(tr("Other mesh"), style = MaterialTheme.typography.bodySmall)
                if (others.isEmpty()) {
                    Text(tr("Add another mesh to cut with or join."), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                }
                others.forEach { other -> ChoiceRow(other.name, m.objectId == other.id) { set(mapOf("object" to other.id)) } }
                if (m.objectId != null && others.none { it.id == m.objectId }) {
                    Text(tr("The mesh it used is gone, so it changes nothing."), style = MaterialTheme.typography.bodySmall, fontStyle = FontStyle.Italic)
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (i == 0) TextButton({ run("modifier.apply", mapOf("id" to o.id)) }, enabled = m.enabled) { Text(tr("Apply")) }
                if (i > 0) TextButton({ run("modifier.move", mapOf("id" to o.id, "index" to i, "to" to i - 1)) }) { Text(tr("Move up")) }
                if (i < o.modifiers.size - 1) TextButton({ run("modifier.move", mapOf("id" to o.id, "index" to i, "to" to i + 1)) }) { Text(tr("Move down")) }
                TextButton({ run("modifier.remove", mapOf("id" to o.id, "index" to i)) }) { Text(tr("Remove")) }
            }
        }
    }
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        TextButton({ run("modifier.add", mapOf("id" to o.id, "type" to "mirror")) }) { Text(tr("Add mirror")) }
        TextButton({ run("modifier.add", mapOf("id" to o.id, "type" to "array")) }) { Text(tr("Add array")) }
        TextButton({ run("modifier.add", mapOf("id" to o.id, "type" to "subdivision")) }) { Text(tr("Add subdivision")) }
        TextButton({ run("modifier.add", mapOf("id" to o.id, "type" to "solidify")) }) { Text(tr("Add solidify")) }
        TextButton({ run("modifier.add", mapOf("id" to o.id, "type" to "boolean")) }) { Text(tr("Add boolean")) }
    }
}

/** A round choice and its [label], picked by a tap, Space or Enter; one of a group, its accessible name is [label]. */
@Composable
private fun ChoiceRow(label: String, picked: Boolean, onPick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().selectable(picked, role = Role.RadioButton, onClick = onPick).padding(end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(picked, onClick = null)
        Text(label, style = MaterialTheme.typography.bodySmall)
    }
}

/** A tick box and its [label], toggled together by a tap, Space or Enter; its accessible name starts with [label]. */
@Composable
private fun CheckRow(label: String, checked: Boolean, name: String = label, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.toggleable(checked, role = Role.Checkbox, onValueChange = onChange).semantics { contentDescription = name }.padding(end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked, onCheckedChange = null)
        Text(label, style = MaterialTheme.typography.bodySmall)
    }
}

private fun kindName(kind: String): String = when (kind) {
    "mesh" -> tr("Mesh")
    "empty" -> tr("Empty")
    else -> kind.replaceFirstChar { it.uppercase() }
}

@Composable
private fun NameField(o: SceneObject, onRename: (String) -> Unit) {
    var text by remember(o.id, o.name) { mutableStateOf(o.name) }
    fun commit() {
        val name = text.trim()
        if (name.isNotEmpty() && name != o.name) onRename(name) else text = o.name
    }
    OutlinedTextField(
        text, { text = it }, singleLine = true, label = { Text(tr("Name")) },
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { commit() }),
        modifier = Modifier.fillMaxWidth().onFocusChanged { if (!it.isFocused) commit() },
    )
}

/** Three fields, X, Y and Z, under [label]; [onCommit] gets all three when one of them changes. */
@Composable
private fun Vec3Fields(id: Long, label: String, value: List<Double>, unit: String, onCommit: (List<Double>) -> Unit) {
    Text(label, style = MaterialTheme.typography.labelLarge)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        listOf("X", "Y", "Z").forEachIndexed { i, axis ->
            NumberField(id, axis, trf("{axis} {property}", "axis" to axis, "property" to label.lowercase()), value[i], unit, Modifier.weight(1f)) { v ->
                onCommit(value.toMutableList().also { it[i] = v })
            }
        }
    }
}

/**
 * A number to type, shown to three places. Its accessible [name] starts with its visible [axis]. A value that
 * isn't a number puts the field back as it was; an unchanged one sends nothing.
 */
@Composable
private fun NumberField(id: Long, axis: String, name: String, value: Double, unit: String, modifier: Modifier, onCommit: (Double) -> Unit) {
    val shown = formatNumber(value, 3)
    var text by remember(id, shown) { mutableStateOf(shown) }
    fun commit() {
        val v = text.trim().replace(',', '.').toDoubleOrNull()
        if (v != null && v.isFinite() && abs(v - value) > 1e-9) onCommit(v)
        // Until the engine answers, and for good if it refuses the value, the field shows the object as it is.
        text = shown
    }
    OutlinedTextField(
        text, { text = it }, singleLine = true, label = { Text(axis) },
        suffix = if (unit.isNotEmpty()) ({ Text(unit) }) else null,
        isError = text.trim().replace(',', '.').toDoubleOrNull() == null,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal, imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { commit() }),
        modifier = modifier.semantics { contentDescription = name }.onFocusChanged { if (!it.isFocused) commit() },
    )
}

/**
 * The steps undo can take back, oldest first, then those redo can make again. The row for where the scene is now
 * carries a tick; a tap on another row undoes or redoes to it.
 */
@Composable
internal fun History(undo: List<String>, redo: List<String>, onUndo: (Int) -> Unit, onRedo: (Int) -> Unit, modifier: Modifier) {
    if (undo.isEmpty() && redo.isEmpty()) {
        Column(modifier.fillMaxSize().padding(12.dp)) {
            Text(tr("Nothing to undo yet. Each change to the scene shows here."), color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
        }
        return
    }
    // The start, every step done, then the undone ones, the next to redo first.
    val rows = buildList {
        add(HistoryRow(tr("The start"), undo = undo.size, redo = 0))
        undo.forEachIndexed { i, label -> add(HistoryRow(tr(label), undo = undo.size - 1 - i, redo = 0)) }
        redo.asReversed().forEachIndexed { i, label -> add(HistoryRow(tr(label), undo = 0, redo = i + 1)) }
    }
    val undone = tr("Undone")
    LazyColumn(modifier.fillMaxSize()) {
        items(rows) { row ->
            val here = row.undo == 0 && row.redo == 0
            val isUndone = row.redo > 0
            Row(
                Modifier.fillMaxWidth()
                    .background(if (here) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface)
                    .clickable(enabled = !here, onClickLabel = if (isUndone) tr("Redo to here") else tr("Undo to here")) {
                        if (row.redo > 0) onRedo(row.redo) else onUndo(row.undo)
                    }
                    .semantics {
                        selected = here
                        if (isUndone) stateDescription = undone
                    }
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    row.label,
                    style = MaterialTheme.typography.bodyMedium,
                    // Undone steps are in italics as well as fainter, so colour is never the only sign.
                    fontStyle = if (isUndone) FontStyle.Italic else FontStyle.Normal,
                    color = if (isUndone) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.weight(1f),
                )
                if (here) Icon(Lucide.Check, contentDescription = null, modifier = Modifier.size(16.dp)) else Spacer(Modifier.width(16.dp))
            }
        }
    }
}

/** One row of the history: how many undos, or redos, bring the scene to it. */
private data class HistoryRow(val label: String, val undo: Int, val redo: Int)
