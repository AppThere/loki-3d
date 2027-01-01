package com.appthere.loki.l3d

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

/** The desktop reads frames back (`l3d_viewport_frame`) and has no window surface of its own yet. */
@Composable
actual fun WindowSurface(view: Long, frames: ViewFrames, onActive: (Boolean) -> Unit, onPress: () -> Unit, onRelease: () -> Unit, modifier: Modifier) = Unit
