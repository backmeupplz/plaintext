package com.borodutch.plaintext

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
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
        // One the browser marks as the username counts after the password too (Firefox's order), over a guess.
        assertEquals(1, user(Kind.Password, Kind.MarkedUsername))
        assertEquals(2, user(Kind.Text, Kind.Password, Kind.MarkedUsername))
        assertEquals(0, user(Kind.MarkedUsername, Kind.Password, Kind.MarkedUsername))
    }

    @Test
    fun codeFields() {
        fun fields(vararg kinds: Kind?) = Fields<Int>().apply { kinds.forEachIndexed { i, k -> add(k, i) } }
        // The code field; never the username, which is still the text before the password.
        assertEquals(2, fields(Kind.Text, Kind.Password, Kind.Code).code)
        assertEquals(0, fields(Kind.Text, Kind.Password, Kind.Code).user)
        // One box per digit: none, so the whole code never goes into the first.
        assertNull(fields(Kind.Code, Kind.Code, Kind.Code, Kind.Code, Kind.Code, Kind.Code).code)
        assertNull(user(Kind.Code, Kind.Password))
        assertTrue(Form.codeish(listOf("smsOTPCode"), null))
        assertTrue(Form.codeish(listOf("2faAppOTPCode"), null))
        assertTrue(Form.codeish(emptyList(), "section-2fa One-Time-Code"))
        assertFalse(Form.codeish(listOf("smsOTPCode1"), "off"))
        assertFalse(Form.codeish(listOf("password"), "current-password"))
    }

    @Test
    fun searchBoxes() {
        for (s in listOf("q null", "search_src_text null", "null null Search the site", "query", "etSearch null", "toolbarSearchInput")) assertTrue(s, Form.searchish(s))
        for (s in listOf("username null", "login_email email", "quantity null", "qr null", "researcher_id null", "jquery null")) assertFalse(s, Form.searchish(s))
    }

    @Test
    fun browserTargets() {
        assertEquals("https://example.com", Form.target("com.android.chrome", "example.com", "https", true))
        assertEquals("http://example.com", Form.target("com.android.chrome", "example.com", null, true))
        // A listed name without its key, or no page at all: the app's own logins.
        assertEquals("androidapp://com.android.chrome", Form.target("com.android.chrome", "example.com", "https", false))
        assertEquals("androidapp://com.android.chrome", Form.target("com.android.chrome", null, null, true))
    }

    @Test
    fun browserCerts() {
        for ((pkg, certs) in Browsers.CERTS) for (c in certs) {
            assertTrue("$pkg $c", c.matches(Regex("([0-9A-F]{2}:){31}[0-9A-F]{2}")))
            assertEquals(32, Browsers.bytes(c).size)
        }
        assertEquals(0xF0.toByte(), Browsers.bytes(Browsers.CERTS.getValue("com.android.chrome")[0])[0])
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
    fun saveKeepsTheNewestPasswordScreen() {
        val site = "https://example.com"
        val name = form(site, "me")
        val pw = form(site, null, current = "pw")
        // A later screen without a password (a code field taken for a username): the password screen is saved, never lent that code.
        val code = form(site, "123456")
        val (f, earlier) = saved(listOf(1 to name, 2 to pw, 3 to code)) { true }!!
        assertSame(pw, f)
        assertEquals(listOf(name), earlier)
        assertEquals("me", username(f, earlier))
        // An old username screen, no longer remembered, lends nothing.
        assertEquals(emptyList<Form>(), saved(listOf(1 to name, 2 to pw)) { it != 1 }!!.second)
        assertNull(saved(listOf(1 to name, 3 to code)) { true })
    }

    @Test
    fun laterScreenKeepsTheSignInSave() {
        val site = "https://example.com"
        fun pw(target: String) = Form(target, "", fieldId, fieldId, null, null, null, null, true)
        val name = form(site, "me")
        val login = pw(site)
        val code = form(site, "123456")
        // A 2FA code taken for a username, or a screen with no login field: the sign-in's password is named again.
        assertEquals(1, signIn(listOf(name, login, code)))
        assertEquals(1, signIn(listOf(name, login, null)))
        // A screen that didn't parse has no site to tell: any earlier sign-in's (its save is filed under that sign-in's own).
        assertEquals(0, signIn(listOf(pw("https://other.com"), null)))
        // A screen with a password of its own keeps it.
        assertEquals(2, signIn(listOf(login, code, pw(site))))
        // Another site's later screen, or a username screen with no sign-in before it, names none.
        assertNull(signIn(listOf(login, form("https://other.com", "me"))))
        assertNull(signIn(listOf(name, code)))
        assertNull(signIn(listOf(null)))
        // A screen with only a one-time code field counts as one that didn't parse: its 2FA page may be on another host.
        fun codeOnly(target: String) = Form(target, "", null, null, null, null, null, null, true, fieldId)
        assertEquals(1, signIn(listOf(name, login, codeOnly(site))))
        assertEquals(1, signIn(listOf(name, login, codeOnly("https://auth.example.net"))))
    }

    @Test
    fun saveIntoSiblingHost() {
        val prod = listOf("https://example.com") to "prod"
        val staging = listOf("https://staging.example.com") to "stage"
        fun into(target: String, password: String, old: String?, vararg same: Pair<List<String>, String>) =
            saveInto(AutofillSave(target, "", "me", password, old), same.toList(), { it.first }, { it.second })
        // This very host's login is the one updated, a sibling's never.
        assertEquals(staging to false, into("https://staging.example.com", "new", null, prod, staging))
        assertNull(into("https://staging.example.com", "stage", null, prod, staging))
        // Only a sibling saved: a new login, unless the current password proves it's that one (it then gets this host).
        assertEquals(null to true, into("https://staging.example.com", "new", null, prod))
        assertEquals(prod to true, into("https://staging.example.com", "new", "prod", prod))
        // An app's own login, its package with an underscore, is never taken for a sibling's.
        val app = listOf("androidapp://com.my_bank.app") to "old"
        assertEquals(app to false, into("androidapp://com.my_bank.app", "new", null, app))
        // Two logins for this host: the one with the form's current password is the one changed.
        val other = listOf("https://example.com") to "other"
        assertEquals(prod to false, into("https://example.com", "new", "prod", other, prod))
        // A sibling with this very password already fills here.
        assertNull(into("https://staging.example.com", "prod", null, prod))
    }

    @Test
    fun hosts() {
        assertEquals("example.com", hostOf("https://www.Example.com./login"))
        assertEquals("example.com", hostOf("example.com"))
        assertEquals("staging.example.com", hostOf("staging.example.com:8443/x"))
        assertEquals("com.example.app", hostOf("androidapp://com.example.app"))
        // URI finds no host in a name with an underscore.
        assertEquals("com.my_bank.app", hostOf("androidapp://com.my_bank.app"))
        assertEquals("my_site.example.com", hostOf("https://me@my_site.example.com:8443/x"))
        // As core reads them: what java.net.URI rejects, a Unicode name in punycode, IPv6 with its port dropped.
        assertEquals("example.com", hostOf("https://example.com/login?r=a b&p=100%"))
        assertEquals("example.com", hostOf("https://example.com\\login"))
        assertEquals("xn--bcher-kva.de", hostOf("https://bücher.de"))
        assertEquals("[::1]", hostOf("http://user@[::1]:80/x"))
        assertEquals("example.com", hostOf("example.com/?next=https://other.com"))
        assertNull(hostOf("https://"))
        assertNull(hostOf("https://:8443/x"))
    }

    @Test
    fun pinnedLogins() {
        // The picker's data is the target itself.
        assertEquals("https://example.com" to null, pinned("https://example.com"))
        assertEquals("androidapp://com.example" to null, pinned("androidapp://com.example"))
        // A login's round-trips, whatever its ids hold.
        val ref = ItemRef("acc/1", "v%2F", "it em:é")
        val data = loginData("https://example.com", ref)
        assertEquals("https://example.com" to ref, pinned(data))
        assertEquals("androidapp://com.example" to ItemRef("a", "b", "c"), pinned(loginData("androidapp://com.example", ItemRef("a", "b", "c"))))
        // Anything else that claims to be one fills nothing.
        assertNull(pinned("plaintext-fill://evil"))
        assertNull(pinned("plaintext-fill:a/b/c/d/e"))
        assertNull(pinned("plaintext-fill:a/b/c/%"))
    }

    @Test
    fun usernamePrefixes() {
        val p = prefixes("Bob.1+x")
        for (t in listOf("", "b", "BO", "bob.1+x")) assertTrue(t, p.matcher(t).matches())
        for (t in listOf("o", "bx", "bob?1", "bob.1+xy")) assertFalse(t, p.matcher(t).matches())
        assertTrue(prefixes("").matcher("").matches())
        assertTrue(prefixes("a😀b").matcher("a😀").matches())
        val long = "x".repeat(300)
        assertTrue(prefixes(long).matcher(long).matches())
        assertFalse(prefixes(long).matcher("y").matches())
    }

    @Test
    fun cardAndIdentityFields() {
        // Android's hints, the tokens a browser passes on as hints, and html autocomplete with its qualifiers.
        assertEquals("cc-number", profileToken(listOf("creditCardNumber"), null))
        assertEquals("cc-csc", profileToken(listOf("creditCardSecurityCode"), null))
        assertEquals("given-name", profileToken(listOf("personGivenName"), null))
        assertEquals("tel", profileToken(listOf("phoneNumber"), null))
        assertEquals("postal-code", profileToken(listOf("shipping", "postal-code"), null))
        assertEquals("cc-exp", profileToken(emptyList(), "section-pay billing cc-exp"))
        assertEquals("tel", profileToken(emptyList(), "home tel-national"))
        assertEquals("email", profileToken(listOf("emailAddress", "username"), null))
        // A login's, a code's, or nothing ours: none. A PIN has no token.
        assertNull(profileToken(listOf("password"), "current-password"))
        assertNull(profileToken(emptyList(), "one-time-code"))
        assertNull(profileToken(emptyList(), "cc-pin"))
        assertNull(profileToken(emptyList(), "shipping"))
        assertNull(profileToken(emptyList(), null))
    }

    @Test
    fun cardHolderFields() {
        fun of(vararg f: ProfileMark) = holderFields(f.toList())
        fun f(token: String, held: Boolean = false, shipping: Boolean = false) = ProfileMark(token, shipping, held)
        assertEquals(listOf(true, true, false, false, false), of(f("name"), f("postal-code"), f("email"), f("cc-number"), f("address-line1", shipping = true)))
        // Any part of an address typed keeps all of theirs; the name goes in all the same. A country the page chose isn't one.
        assertEquals(listOf(true, false, false), of(f("given-name"), f("address-line1"), f("address-level2", held = true)))
        assertEquals(listOf(false, false, true), of(f("given-name", held = true), f("family-name"), f("street-address")))
        assertEquals(listOf(true, true), of(f("address-line1"), f("country", held = true)))
        assertEquals(listOf(true, false), of(f("address-line1"), f("address-level2", held = true, shipping = true)))
    }

    @Test
    fun profileRowData() {
        val target = "https://shop.example/pay?x=1#/a"
        assertEquals(target to "card", profilePinned(profileData(target, "card")))
        assertEquals("androidapp://com.example" to "identity", profilePinned(profileData("androidapp://com.example", "identity")))
        assertNull(profilePinned("https://shop.example"))
        assertNull(profilePinned("plaintext-profile:card"))
    }
}
