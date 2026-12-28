package com.borodutch.plaintext

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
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
    /** The system's languages for this activity, before [L10n.wrap]: what onConfigurationChanged compares against. */
    private var locales = ""

    override fun attachBaseContext(base: Context) {
        locales = base.resources.configuration.locales.toLanguageTags()
        super.attachBaseContext(L10n.wrap(base))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        secureWindow()
        enableEdgeToEdge()
        setContent { PlaintextTheme { Root() } }
        openInbox(intent)
        // Not again when the system brings the app back with the intent that once started it.
        if (savedInstanceState == null && intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) openLink(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        openInbox(intent)
        openLink(intent)
    }

    /** An item link (`plaintext://item/…`) or a one-time code's (`otpauth://totp/…`), from any app or page. */
    private fun openLink(i: Intent) {
        val link = i.data?.takeIf { i.action == Intent.ACTION_VIEW } ?: return
        model.openLink(link.toString())
    }

    /** An approval's notification ([Approvals]) opens the Inbox; once, so a recreated activity doesn't again. */
    private fun openInbox(i: Intent) {
        if (!i.getBooleanExtra(Approvals.OPEN_INBOX, false)) return
        i.removeExtra(Approvals.OPEN_INBOX)
        // Not over an open editor or Add account: switching tabs would throw away what's typed there. The Inbox's
        // badge still counts it.
        if (model.locked) model.inboxNext = true
        else if (model.stack.none { it.isEditor || it == Route.AddAccount }) model.select(Tab.Inbox)
    }

    // The language changed (Settings → Language or the system's): the activity handles locale changes itself, so
    // nothing would show the new strings until it's recreated.
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (newConfig.locales.toLanguageTags() != locales) {
            L10n.update(this)
            recreate()
        }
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
        model.toBack = { moveTaskToBack(true) }
    }

    override fun onPause() {
        super.onPause()
        model.toBack = null
    }

    override fun onStop() {
        super.onStop()
        model.backgrounded(isChangingConfigurations)
    }
}
