package com.appthere.loki.l3d

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

/**
 * A native window surface the engine draws 3D view [view] onto, where the platform has one: a `SurfaceView` on Android.
 * While it is up, [onActive] is told true; the view then presents frames with [ViewFrames.present] instead of reading
 * them back, and the surface sends its own pointer input, the platform's raw samples, to the engine. [onPress] is
 * called when a press starts, so the view can take keyboard focus, and [onRelease] when a pointer goes up, so the window
 * can read the selection a click may have changed.
 *
 * The desktop has none yet: it draws nothing and the view goes on reading frames back.
 */
@Composable
expect fun WindowSurface(view: Long, frames: ViewFrames, onActive: (Boolean) -> Unit, onPress: () -> Unit, onRelease: () -> Unit, modifier: Modifier)
