package com.borodutch.plaintext

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AutofillTest {
    /** The username [Fields] picks from fields of these kinds, in order (each named by its index). */
    private fun user(vararg kinds: Kind?) = Fields<Int>().apply { kinds.forEachIndexed { i, k -> add(k, i) } }.user

    @Test
    fun usernameGuess() {
        assertEquals(0, user(Kind.Text, Kind.Password))
        assertEquals(1, user(Kind.Text, Kind.Username, Kind.Password))
        // A search box (no kind) before the password is no username.
        assertNull(user(null, Kind.Password))
        assertEquals(0, user(Kind.Text, null, Kind.Password))
        // An email after the password is never the username.
        assertEquals(0, user(Kind.Text, Kind.Password, Kind.Username))
        assertNull(user(Kind.Password, Kind.Username))
        assertNull(user(null, Kind.Password, Kind.Username))
        assertEquals(0, user(Kind.Username))
    }

    @Test
    fun searchBoxes() {
        for (s in listOf("q null", "search_src_text null", "null null Search the site", "query", "etSearch null", "toolbarSearchInput")) assertTrue(s, Form.searchish(s))
        for (s in listOf("username null", "login_email email", "quantity null", "qr null", "researcher_id null", "jquery null")) assertFalse(s, Form.searchish(s))
    }

    /** AutofillId has no public constructor (and android.jar's stubs throw): one made without running any. */
    private val fieldId = sun.misc.Unsafe::class.java.getDeclaredField("theUnsafe").run { isAccessible = true; get(null) as sun.misc.Unsafe }
        .allocateInstance(android.view.autofill.AutofillId::class.java) as android.view.autofill.AutofillId

    private fun form(target: String, username: String?, field: Boolean = username != null, current: String? = null, new: String? = null) =
        Form(target, "", if (field) fieldId else null, null, username, current, null, new, true)

    @Test
    fun multiStepUsername() {
        val site = "https://example.com"
        assertEquals("me", username(form(site, null), listOf(form(site, "me"))))
        assertEquals("now", username(form(site, "now"), listOf(form(site, "me"))))
        // Another site's earlier screen in the same browser tab is never used.
        assertNull(username(form(site, null), listOf(form("https://other.com", "me"))))
        // Nor when this screen has a username field of its own, left empty, or is a change-password form.
        assertNull(username(form(site, null, field = true), listOf(form(site, "me"))))
        assertNull(username(form(site, null, current = "old", new = "new"), listOf(form(site, "me"))))
        // A sign-up's password and confirmation are no change of password.
        assertEquals("me", username(form(site, null, current = "pw", new = "pw"), listOf(form(site, "me"))))
        // Earlier screens with two usernames: no telling which one this password goes with.
        assertNull(username(form(site, null), listOf(form(site, "alice"), form(site, "bob"))))
        assertEquals("me", username(form(site, null), listOf(form(site, "me"), form(site, null), form(site, "me"))))
    }

    @Test
    fun hosts() {
        assertEquals("example.com", hostOf("https://www.Example.com./login"))
        assertEquals("example.com", hostOf("example.com"))
        assertEquals("staging.example.com", hostOf("staging.example.com:8443/x"))
        assertEquals("com.example.app", hostOf("androidapp://com.example.app"))
    }
}
