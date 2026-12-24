package com.borodutch.plaintext

import android.app.Activity

/** The build without Google's libraries (F-Droid, the release's APK) has no Google Play billing: it pays through [linksOut]. */
class Play(@Suppress("unused") model: Model) {
    class Offer(val price: String, val title: String)

    suspend fun offers(@Suppress("unused") products: List<String>): List<Offer> = emptyList()
    suspend fun buy(@Suppress("unused") activity: Activity, @Suppress("unused") offer: Offer, @Suppress("unused") buyer: String) {}
    fun resend() {}
    fun askToRate(@Suppress("unused") activity: Activity, @Suppress("unused") ready: (Boolean) -> Boolean) {}
}
