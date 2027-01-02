package com.appthere.loki.l3d

import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject

// Loki 3D starts on Loki Grid's neutral colours, with the 3D view's own below.

val LightColors = lightColorScheme(
    primary = Color(0xFF1F6FC5),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFCEDEF0),
    onPrimaryContainer = Color(0xFF1C3756),
    secondaryContainer = Color(0xFFD6E3F2),
    onSecondaryContainer = Color(0xFF1B1F26),
    background = Color(0xFFF4F6F9),
    onBackground = Color(0xFF1B1F26),
    surface = Color(0xFFF8FAFB),
    onSurface = Color(0xFF1B1F26),
    surfaceVariant = Color(0xFFE3E5E8),
    onSurfaceVariant = Color(0xFF51555B),
    surfaceContainerLowest = Color.White,
    surfaceContainer = Color(0xFFEBEDF1),
    surfaceContainerHigh = Color(0xFFE5E7EA),
    outline = Color(0xFF7D8085),
    outlineVariant = Color(0xFFD1D4D7),
)

val DarkColors = darkColorScheme(
    primary = Color(0xFF84B0DF),
    onPrimary = Color(0xFF121316),
    primaryContainer = Color(0xFF374656),
    onPrimaryContainer = Color(0xFFCEDAE6),
    secondaryContainer = Color(0xFF2E3947),
    onSecondaryContainer = Color(0xFFE1E4E8),
    background = Color(0xFF16181C),
    onBackground = Color(0xFFE1E4E8),
    surface = Color(0xFF1F2125),
    onSurface = Color(0xFFE1E4E8),
    surfaceVariant = Color(0xFF2E3034),
    onSurfaceVariant = Color(0xFFAEB1B5),
    surfaceContainerLowest = Color(0xFF0F1114),
    surfaceContainer = Color(0xFF222428),
    surfaceContainerHigh = Color(0xFF2A2C30),
    outline = Color(0xFF86888C),
    outlineVariant = Color(0xFF3F4145),
)

/** The colours the 3D view draws with, one set per theme; the engine takes them as `viewport.style`. */
class ViewPalette(
    val background: Color,
    val grid: Color,
    /** The ground's X axis: red, as every 3D tool draws it, and never the only sign of it (it is also a line). */
    val axisX: Color,
    /** The Y axis's handles: green. */
    val axisY: Color,
    /** The ground's Z axis: blue. */
    val axisZ: Color,
    val mesh: Color,
    /** Edges drawn over lit faces, with the "edges" shading: dark enough to read against the mesh, tinted or not. */
    val wire: Color,
    val empty: Color,
    /** What is selected: the engine tints selected meshes with it and outlines their bounds, so it is never colour alone. */
    val selected: Color,
    /** Edges marked as UV seams in Edit mode: the engine also draws them wider than other edges, so never colour alone. */
    val seam: Color,
    /** The pen test's strokes and tilt marks. */
    val stroke: Color,
    val tilt: Color,
) {
    /** As `viewport.style` takes it: each colour `[r, g, b]` from 0 to 1. */
    fun toStyle(): JsonObject = buildJsonObject {
        for ((name, c) in listOf("background" to background, "grid" to grid, "axis_x" to axisX, "axis_y" to axisY, "axis_z" to axisZ, "mesh" to mesh, "wire" to wire, "empty" to empty, "selected" to selected, "seam" to seam, "stroke" to stroke, "tilt" to tilt)) {
            put(name, buildJsonArray { add(c.red); add(c.green); add(c.blue) })
        }
    }
}

val LightView = ViewPalette(
    background = Color(0xFFE9ECF0),
    grid = Color(0xFFC6CBD2),
    axisX = Color(0xFFC8453B),
    axisY = Color(0xFF2F8A3C),
    axisZ = Color(0xFF2E6FB8),
    mesh = Color(0xFFB4BAC3),
    wire = Color(0xFF3A3F47),
    empty = Color(0xFF1F6FC5),
    selected = Color(0xFFB85C00),
    seam = Color(0xFF9C1050),
    stroke = Color(0xFF1F6FC5),
    tilt = Color(0xFFB86A12),
)

val DarkView = ViewPalette(
    background = Color(0xFF1A1C20),
    grid = Color(0xFF363940),
    axisX = Color(0xFFE0685E),
    axisY = Color(0xFF6CC070),
    axisZ = Color(0xFF5E97D8),
    mesh = Color(0xFFA8ADB5),
    wire = Color(0xFF2A2D33),
    empty = Color(0xFF84B0DF),
    selected = Color(0xFFF0A040),
    seam = Color(0xFF8E1048),
    stroke = Color(0xFF84B0DF),
    tilt = Color(0xFFE8A54A),
)
