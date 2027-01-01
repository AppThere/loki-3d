package com.appthere.loki.l3d

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEvent
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isAltPressed
import androidx.compose.ui.input.pointer.isCtrlPressed
import androidx.compose.ui.input.pointer.isMetaPressed
import androidx.compose.ui.input.pointer.isPrimaryPressed
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.isShiftPressed
import androidx.compose.ui.input.pointer.isTertiaryPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.appthere.loki.kit.penPose
import com.appthere.loki.kit.rgbaToImageBitmap
import com.appthere.loki.kit.tr
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.withContext

/** How often the status bar's frame time and pen reading are read from the engine. */
private const val STATS_EVERY_NS = 500_000_000L

/** Degrees an arrow key turns the view. */
private const val KEY_TURN = 15.0

/** How much one press of + or − zooms. */
private const val KEY_ZOOM = 1.25

/** The render thread: frames are drawn one at a time, off the UI thread, so a heavy frame never blocks input. */
@OptIn(ExperimentalCoroutinesApi::class)
private val renderThread = Dispatchers.Default.limitedParallelism(1)

/**
 * The 3D view. The engine draws it with wgpu: on Android straight onto a window surface ([WindowSurface]), elsewhere
 * into pixels it hands over each time something changed (the plan's readback path). Pointer input goes to the engine
 * as packed samples, where the gestures are; the keys below go through commands, so the view works without a pointer:
 *
 * arrows orbit, + and − zoom, Home frames everything.
 *
 * A click or tap on an object selects it in the engine; [onRelease] is called when a pointer goes up, so the window
 * reads the scene again and shows the new selection.
 */
@Composable
fun SceneView(
    client: SceneClient?,
    frames: ViewFrames?,
    palette: ViewPalette,
    runCommand: (String, Map<String, Any>) -> Unit,
    onStats: (ViewStats) -> Unit,
    onRelease: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    var size by remember { mutableStateOf(IntSize.Zero) }
    var view by remember { mutableStateOf<Long?>(null) }
    var image by remember { mutableStateOf<ImageBitmap?>(null) }
    var problem by remember { mutableStateOf("") }
    var onSurface by remember { mutableStateOf(false) }
    val scale = LocalDensity.current.density
    val focus = remember { FocusRequester() }
    val statsSink by rememberUpdatedState(onStats)
    val releaseSink by rememberUpdatedState(onRelease)
    val packer = remember { InputPacker() }

    // Open the view once it has a size, then keep the engine told of its size.
    LaunchedEffect(client, frames, size, scale) {
        if (client == null || frames == null || size.width <= 0 || size.height <= 0) return@LaunchedEffect
        val current = view
        withContext(Dispatchers.Default) {
            runCatching {
                if (current == null) client.attachView(size.width, size.height, scale, palette.toStyle()) else current.also { client.resizeView(it, size.width, size.height, scale) }
            }
        }.onSuccess { view = it; problem = "" }.onFailure { problem = it.message ?: tr("The 3D view could not open.") }
    }
    LaunchedEffect(view, palette) {
        val id = view ?: return@LaunchedEffect
        withContext(Dispatchers.Default) { runCatching { client?.styleView(id, palette.toStyle()) } }
    }
    DisposableEffect(client) {
        onDispose { view?.let { id -> runCatching { client?.detachView(id) } } }
    }

    // Each frame of the window: draw if the engine says anything changed, and now and then read its stats.
    LaunchedEffect(view, frames) {
        val id = view ?: return@LaunchedEffect
        val f = frames ?: return@LaunchedEffect
        var lastStats = 0L
        var lastFrames = 0L
        while (true) {
            val now = withFrameNanos { it }
            // Onto the window surface where there is one; otherwise the pixels come back to be shown as an image.
            val frame = withContext(renderThread) { runCatching { if (f.present(id) == NO_SURFACE) f.frame(id) else null }.getOrNull() }
            if (frame != null) image = rgbaToImageBitmap(frame.width, frame.height, frame.rgba)
            if (now - lastStats > STATS_EVERY_NS) {
                val seconds = (now - lastStats) / 1e9
                lastStats = now
                withContext(Dispatchers.Default) { runCatching { client?.viewStats(id) }.getOrNull() }?.let {
                    // Frames drawn since the last look: the view draws only when something changes, so this is the
                    // rate while it moves and 0 while it rests.
                    val fps = if (lastFrames == 0L) 0.0 else (it.frames - lastFrames) / seconds
                    lastFrames = it.frames
                    problem = it.error
                    statsSink(it.copy(fps = fps))
                }
            }
        }
    }

    val description = tr("3D view. Drag to orbit, scroll to zoom; arrow keys orbit, plus and minus zoom, Home frames everything, Delete deletes the selection.")
    Box(
        modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.surfaceContainerLowest)
            .onSizeChanged { size = it }
            .semantics { contentDescription = description }
            .focusRequester(focus)
            .focusable()
            .onKeyEvent { e ->
                if (e.type != KeyEventType.KeyDown || view == null) return@onKeyEvent false
                when (e.key) {
                    Key.DirectionLeft -> runCommand("view.orbit", mapOf("yaw" to -KEY_TURN))
                    Key.DirectionRight -> runCommand("view.orbit", mapOf("yaw" to KEY_TURN))
                    Key.DirectionUp -> runCommand("view.orbit", mapOf("pitch" to KEY_TURN))
                    Key.DirectionDown -> runCommand("view.orbit", mapOf("pitch" to -KEY_TURN))
                    Key.Plus, Key.Equals, Key.NumPadAdd -> runCommand("view.zoom", mapOf("factor" to KEY_ZOOM))
                    Key.Minus, Key.NumPadSubtract -> runCommand("view.zoom", mapOf("factor" to 1 / KEY_ZOOM))
                    Key.MoveHome -> runCommand("view.frameAll", emptyMap())
                    Key.Delete, Key.Backspace -> runCommand("object.delete", emptyMap())
                    else -> return@onKeyEvent false
                }
                true
            }
            .pointerInput(view, frames, onSurface) {
                val id = view ?: return@pointerInput
                val f = frames ?: return@pointerInput
                // The window surface sends its own, rawer samples, so these would be the same input twice.
                if (onSurface) return@pointerInput
                awaitPointerEventScope {
                    while (true) {
                        val event = awaitPointerEvent()
                        if (event.type == PointerEventType.Press) runCatching { focus.requestFocus() }
                        packer.clear()
                        for (change in event.changes) pack(packer, event, change)
                        if (packer.count > 0) f.input(id, packer.packed(), packer.count)
                        event.changes.forEach { it.consume() }
                        if (event.type == PointerEventType.Release) releaseSink()
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        val id = view
        if (id != null && frames != null) {
            WindowSurface(id, frames, onActive = { onSurface = it }, onPress = { runCatching { focus.requestFocus() } }, onRelease = { releaseSink() }, modifier = Modifier.fillMaxSize())
        }
        val frame = image
        if (frame != null && !onSurface) Image(frame, contentDescription = null, contentScale = ContentScale.FillBounds, modifier = Modifier.fillMaxSize())
        val note = when {
            client == null -> ""
            frames == null -> tr("The engine library has no 3D view functions, so the view can't draw. Rebuild it with scripts/build-desktop.sh.")
            problem.isNotEmpty() -> problem
            else -> ""
        }
        if (note.isNotEmpty()) {
            Text(note, color = MaterialTheme.colorScheme.error, textAlign = TextAlign.Center, modifier = Modifier.widthIn(max = 420.dp).padding(16.dp))
        }
    }
}

/** Packs one pointer change, with the samples the platform coalesced into it first, oldest first. */
private fun pack(packer: InputPacker, event: PointerEvent, change: PointerInputChange) {
    val device = when (change.type) {
        PointerType.Touch -> InputPacker.TOUCH
        PointerType.Stylus -> InputPacker.PEN
        PointerType.Eraser -> InputPacker.ERASER
        else -> InputPacker.MOUSE
    }
    val m = event.keyboardModifiers
    var flags = 0
    if (m.isShiftPressed) flags = flags or InputPacker.SHIFT
    if (m.isCtrlPressed) flags = flags or InputPacker.CTRL
    if (m.isAltPressed) flags = flags or InputPacker.ALT
    if (m.isMetaPressed) flags = flags or InputPacker.META
    val pose = if (device == InputPacker.PEN || device == InputPacker.ERASER) penPose(event, change) else null
    var buttons = 0
    if (device == InputPacker.MOUSE) {
        if (event.buttons.isPrimaryPressed) buttons = buttons or InputPacker.PRIMARY
        if (event.buttons.isSecondaryPressed) buttons = buttons or InputPacker.SECONDARY
        if (event.buttons.isTertiaryPressed) buttons = buttons or InputPacker.MIDDLE
    } else if (change.pressed) {
        buttons = InputPacker.PRIMARY
    }
    if (pose?.barrel == true) buttons = buttons or InputPacker.BARREL
    val phase = when (event.type) {
        PointerEventType.Press -> InputPacker.DOWN
        PointerEventType.Release -> InputPacker.UP
        PointerEventType.Scroll -> InputPacker.SCROLL
        PointerEventType.Move -> if (change.pressed) InputPacker.MOVE else InputPacker.HOVER
        else -> InputPacker.HOVER
    }
    val tiltX = pose?.tiltX ?: 0f
    val tiltY = pose?.tiltY ?: 0f
    if (phase == InputPacker.MOVE) {
        for (h in change.historical) {
            packer.add(change.id.value, device, phase, flags or InputPacker.COALESCED, h.position.x, h.position.y, change.pressure, tiltX, tiltY, buttons, h.uptimeMillis * 1_000_000)
        }
    }
    val pressure = if (device == InputPacker.MOUSE) (if (buttons != 0) 1f else 0f) else change.pressure
    packer.add(
        change.id.value, device, phase, flags, change.position.x, change.position.y, pressure, tiltX, tiltY, buttons, change.uptimeMillis * 1_000_000,
        change.scrollDelta.x, change.scrollDelta.y,
    )
}
