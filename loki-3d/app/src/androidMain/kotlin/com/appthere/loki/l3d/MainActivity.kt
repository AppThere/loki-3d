package com.appthere.loki.l3d

import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import com.appthere.loki.kit.HostActivity
import com.appthere.loki.kit.NativeSession
import com.appthere.loki.kit.borrowed

/** The engine for the whole process: the open scene lives in it, so the activity never owns it. */
private val engine: NativeSession? by lazy { openEngine() }

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        HostActivity.attach(this)
        enableEdgeToEdge(statusBarStyle = SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT))
        val native = engine
        setContent { App(native?.borrowed()) }
    }

    override fun onResume() {
        super.onResume()
        HostActivity.attach(this)
    }

    override fun onDestroy() {
        HostActivity.detach(this)
        super.onDestroy()
    }
}
