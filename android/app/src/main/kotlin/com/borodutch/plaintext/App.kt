package com.borodutch.plaintext

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter

class App : Application() {
    lateinit var model: Model
        private set

    override fun onCreate() {
        super.onCreate()
        model = Model(this)
        // Lock when the screen turns off. Screen-on too: Android 14 and later hold these back from a cached process
        // (see [Model.lockIfIdle]) and may deliver only the last, and the screen came on only after it was off.
        registerReceiver(object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) = model.lock()
        }, IntentFilter(Intent.ACTION_SCREEN_OFF).apply { addAction(Intent.ACTION_SCREEN_ON) })
    }
}

val Context.model: Model get() = (applicationContext as App).model
