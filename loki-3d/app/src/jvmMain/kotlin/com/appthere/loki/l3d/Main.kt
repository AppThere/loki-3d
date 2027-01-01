package com.appthere.loki.l3d

import androidx.compose.runtime.remember
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import com.appthere.loki.kit.nameMacApplication

// The engine through the FFI crate (ffi/, built by scripts/build-desktop.sh). Without the library the window still
// opens and says that nothing can run.
fun main() = application {
    nameMacApplication(APP_NAME)
    val engine = remember { openEngine() }
    val frames = remember { if (engine != null) viewFrames() else null }
    Window(onCloseRequest = { engine?.close(); exitApplication() }, title = APP_NAME, state = rememberWindowState(size = DpSize(1200.dp, 800.dp))) {
        App(engine, frames)
    }
}
