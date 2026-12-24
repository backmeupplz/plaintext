package com.borodutch.plaintext

import android.content.Context

/**
 * When Google Play's own rating dialog may come up (UI.md "Rating"). The two dates it needs stay on this phone. The Apple
 * apps' `RatingPrompt` has the same rule.
 */
object RatingPrompt {
    private const val DAY = 86_400_000L

    /** A week since the first unlock here, 10 items, and not in the last 120 days ([last] 0: never). */
    fun due(now: Long, first: Long, last: Long, items: Int) = now - first >= 7 * DAY && items >= 10 && (last == 0L || now - last >= 120 * DAY)

    private fun prefs(c: Context) = c.getSharedPreferences("rating", Context.MODE_PRIVATE)

    /** The app was unlocked (or just signed up): the first time counts. */
    fun used(c: Context) = prefs(c).run { if (!contains("first")) edit().putLong("first", System.currentTimeMillis()).apply() }

    /** The last account left this phone: the week starts over with whoever comes next, the 120 days don't. */
    fun forget(c: Context) = prefs(c).edit().remove("first").apply()

    fun due(c: Context, items: Int): Boolean {
        val now = System.currentTimeMillis()
        return prefs(c).run { due(now, getLong("first", now), getLong("last", 0), items) }
    }

    /** The dialog was asked for: the one time for 120 days. */
    fun asked(c: Context) = prefs(c).edit().putLong("last", System.currentTimeMillis()).apply()
}
