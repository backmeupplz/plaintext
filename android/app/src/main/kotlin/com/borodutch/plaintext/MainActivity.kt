package com.borodutch.plaintext

import android.app.Activity
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.fragment.app.FragmentActivity

/**
 * No screenshots, screen recordings or recents thumbnails of any screen (dialogs and menus inherit it); debug builds
 * leave that off so the screenshot script can capture screens. Other apps' overlays hide while it's in front (Android
 * 12 and later), so none can cover part of it or pass taps through (see [unobscured] for 10 and 11).
 */
fun Activity.secureWindow() {
    if (!BuildConfig.DEBUG) window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
    if (Build.VERSION.SDK_INT >= 31) window.setHideOverlayWindows(true)
}

class MainActivity : FragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        secureWindow()
        enableEdgeToEdge()
        setContent { PlaintextTheme { Root() } }
    }

    override fun onUserInteraction() {
        super.onUserInteraction()
        model.touch()
    }

    override fun onStart() {
        super.onStart()
        model.foregrounded()
    }

    // Back from a picker, share sheet or permission dialog (the translucent ones never stop the activity).
    override fun onResume() {
        super.onResume()
        model.external = false
    }

    override fun onStop() {
        super.onStop()
        model.backgrounded(isChangingConfigurations)
    }
}
