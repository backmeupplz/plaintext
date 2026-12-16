package com.borodutch.plaintext

import android.annotation.SuppressLint
import android.app.Activity
import android.app.PendingIntent
import android.app.assist.AssistStructure
import android.content.Context
import android.content.Intent
import android.content.IntentSender
import android.net.Uri
import android.os.Bundle
import android.os.CancellationSignal
import android.os.SystemClock
import android.service.autofill.AutofillService
import android.service.autofill.Dataset
import android.service.autofill.FillCallback
import android.service.autofill.FillContext
import android.service.autofill.FillRequest
import android.service.autofill.FillResponse
import android.service.autofill.SaveCallback
import android.service.autofill.SaveInfo
import android.service.autofill.SaveRequest
import android.service.autofill.TextValueSanitizer
import android.text.InputType
import android.view.View
import android.view.WindowManager
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.autofill.AutofillValue
import android.widget.RemoteViews
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import java.net.URLDecoder
import java.net.URLEncoder
import java.util.regex.Pattern
import uniffi.plaintext_ffi.ItemSummary
import uniffi.plaintext_ffi.totpCode

/**
 * The fields of a screen Autofill asked about, and what they belong to: a web page (only when a
 * known browser, see [Browsers], says so) or the app itself, named `androidapp://<package>` as saved logins name apps.
 */
class Form(
    val target: String, val label: String, val username: AutofillId?, val password: AutofillId?, val usernameValue: String?, val passwordValue: String?,
    /** A sign-up or change-password form's new password: saved, never filled. */
    val newPassword: AutofillId?, val newPasswordValue: String?,
    /** Whether [target] is what the site really is, so it may be saved: not when a browser left out the scheme. */
    val exact: Boolean,
    /** A one-time code field: filled with a saved login's current code, never saved. */
    val code: AutofillId? = null,
    /**
     * A web page inside an app that isn't a known browser (an in-app browser, a browser [Browsers] doesn't list): the
     * app's word for the page's address isn't trusted, and the page isn't the app, so the app's own logins aren't
     * offered to it in the keyboard's suggestions, and nothing is saved or remembered for it. The picker still lists
     * them, and fills one, or any login the person searches for, once they confirm it for the page it names.
     */
    val unverified: Boolean = false,
) {
    /** The fields a saved login fills. */
    val ids get() = listOfNotNull(username, password, code).toTypedArray()

    /** Whether [s] has something to fill here: a password into the login fields, a one-time code into the code field. */
    fun fills(s: ItemSummary) = s.hasPassword && (username ?: password) != null || s.hasTotp && code != null

    /** [label] as shown when asking which login to fill: an app also by its package, since any app can call itself "Google". */
    val shown get() = target.removePrefix("androidapp://").let { pkg -> if (pkg == target || pkg == label) label else "$label ($pkg)" }

    companion object {
        /**
         * The page or app to match logins against: the page only when [browser] (see [Browsers]), since any other app
         * can claim any domain in its views. A browser without a scheme counts as http, so https logins stay out.
         */
        fun target(pkg: String, domain: String?, scheme: String?, browser: Boolean): String =
            if (domain != null && browser) "${scheme ?: "http"}://$domain" else "androidapp://$pkg"

        fun parse(context: Context, s: AssistStructure): Form? {
            val pkg = s.activityComponent.packageName
            if (pkg == context.packageName) return null
            // Each field with the page (or frame) it sits in: the nearest web domain above it.
            class F(val node: AssistStructure.ViewNode, val domain: String?, val scheme: String?)
            val fields = Fields<F>()
            fun walk(n: AssistStructure.ViewNode, domain: String?, scheme: String?) {
                val (d, sch) = if (!n.webDomain.isNullOrEmpty()) n.webDomain to n.webScheme else domain to scheme
                if (n.autofillId != null && n.autofillType == View.AUTOFILL_TYPE_TEXT && n.visibility == View.VISIBLE) fields.add(kind(n), F(n, d, sch))
                for (i in 0 until n.childCount) walk(n.getChildAt(i), d, sch)
            }
            for (i in 0 until s.windowNodeCount) walk(s.getWindowNodeAt(i).rootViewNode, null, null)
            var user = fields.user
            val pass = fields.pass
            var newPass = fields.newPass
            var code = fields.code
            // A 2FA step's screen may have nothing but the code field.
            val main = pass ?: newPass ?: user ?: code ?: return null
            // Fields in another frame than the password: no telling which site they belong to.
            if (user?.domain != main.domain) user = null
            if (newPass?.domain != main.domain) newPass = null
            if (code?.domain != main.domain) code = null
            val target = target(pkg, main.domain, main.scheme, main.domain != null && Browsers.trusted(context, pkg))
            val app = target.startsWith("androidapp://")
            // ponytail: a page in an app that isn't a known browser gets the picker only; checking the app's Digital
            // Asset Links for the page's domain would let an app's own web sign-in fill in one tap again.
            val unverified = app && main.domain != null
            val label = if (unverified) "${main.domain!!.removePrefix("www.")} in ${appLabel(context, pkg)}" else if (app) appLabel(context, pkg) else main.domain!!.removePrefix("www.")
            fun text(f: F?) = f?.node?.autofillValue?.takeIf { it.isText }?.textValue?.toString()?.takeIf { it.isNotEmpty() }
            return Form(
                target, label, user?.node?.autofillId, pass?.node?.autofillId, text(user), text(pass),
                newPass?.node?.autofillId, text(newPass), !unverified && (app || main.scheme != null), code?.node?.autofillId, unverified,
            )
        }

        private val USERISH = Regex("user|mail|login|account|e-mail|phone", RegexOption.IGNORE_CASE)
        private val NEWISH = Regex("new|confirm|repeat|retype", RegexOption.IGNORE_CASE)
        private val SEARCHISH = Regex("(^|[^a-z])(search|query)|(^|[^a-z0-9])q([^a-z0-9]|$)", RegexOption.IGNORE_CASE)

        /** A search box, never a username: `q` is the usual name of one on the web. camelCase words count (`etSearch`). */
        internal fun searchish(s: String) = SEARCHISH.containsMatchIn(s.replace(Regex("([a-z])([A-Z])"), "$1 $2"))

        /**
         * A field for a one-time code, by its Autofill hints or its html `autocomplete`, whatever its input type (often a
         * number). Not the per-digit hints (`smsOTPCode1`…); a page's per-digit boxes all marked so are left out by [Fields].
         */
        internal fun codeish(hints: List<String>, autocomplete: String?) =
            hints.any { it.lowercase() in CODE_HINTS } || autocomplete.orEmpty().lowercase().split(' ').contains("one-time-code")

        private val CODE_HINTS = setOf("smsotpcode", "2faappotpcode", "one-time-code")

        private fun kind(n: AssistStructure.ViewNode): Kind? {
            val hints = n.autofillHints.orEmpty().map { it.lowercase() }
            val a = n.htmlInfo?.attributes.orEmpty().associate { it.first.lowercase() to it.second.orEmpty() }
            // One box per digit marked on the first box only (maxlength 1): left alone, as the whole code doesn't fit in it.
            if (codeish(hints, a["autocomplete"])) return Kind.Code.takeIf { (a["maxlength"]?.toIntOrNull() ?: n.maxTextLength) !in 1..5 }
            // A new password (autocomplete="new-password", the newPassword hint, or a field named so) is never filled with a saved one.
            val new = hints.any { "new" in it && "password" in it } || "new-password" in a["autocomplete"].orEmpty().lowercase() ||
                NEWISH.containsMatchIn(if (n.htmlInfo != null) "${a["name"]} ${a["id"]}" else "${n.idEntry} ${n.hint}")
            val password = if (new) Kind.NewPassword else Kind.Password
            if (hints.any { "password" in it }) return password
            if (hints.any { it == "username" || "email" in it }) return Kind.Username
            n.htmlInfo?.let { h ->
                if (h.tag != "input") return null
                return when (a["type"]?.lowercase()) {
                    "password" -> password
                    "email" -> Kind.Username
                    "text", "tel", null, "" -> when {
                        Regex("username|email").containsMatchIn(a["autocomplete"].orEmpty()) -> Kind.Username
                        searchish("${a["name"]} ${a["id"]} ${a["placeholder"]} ${a["aria-label"]}") -> null
                        USERISH.containsMatchIn("${a["name"]} ${a["id"]}") -> Kind.Username
                        else -> Kind.Text
                    }
                    else -> null
                }
            }
            val t = n.inputType
            if (t and InputType.TYPE_MASK_CLASS != InputType.TYPE_CLASS_TEXT) return null
            return when (t and InputType.TYPE_MASK_VARIATION) {
                InputType.TYPE_TEXT_VARIATION_PASSWORD, InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD, InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD -> password
                InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS, InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS -> Kind.Username
                InputType.TYPE_TEXT_VARIATION_FILTER -> null
                else -> when {
                    searchish("${n.idEntry} ${n.hint}") -> null
                    USERISH.containsMatchIn("${n.idEntry} ${n.hint}") -> Kind.Username
                    else -> Kind.Text
                }
            }
        }

        private fun appLabel(context: Context, pkg: String) = runCatching {
            context.packageManager.run { getApplicationLabel(getApplicationInfo(pkg, 0)).toString() }
        }.getOrDefault(pkg)
    }
}

internal enum class Kind { Username, Password, NewPassword, Text, Code }

/**
 * The login fields of a screen, from its fields in order. With no field named a username, the text
 * field just before the password is taken for one. Pure, so the guess can be tested (AutofillTest).
 */
internal class Fields<T> {
    var user: T? = null
    var pass: T? = null
    var newPass: T? = null
    /** The one code field; null when there are several, one box per digit, where the whole code doesn't fit in the first. */
    val code get() = codes.singleOrNull()
    private val codes = mutableListOf<T>()
    private var lastText: T? = null

    fun add(kind: Kind?, f: T) {
        val afterPassword = pass != null || newPass != null
        when (kind) {
            Kind.Password -> if (pass == null) { pass = f; if (user == null) user = lastText }
            Kind.NewPassword -> if (newPass == null) { newPass = f; if (user == null) user = lastText }
            // One after the password is something else, such as a newsletter's email.
            Kind.Username -> if (user == null && !afterPassword) user = f
            Kind.Text -> if (!afterPassword) lastText = f
            Kind.Code -> codes += f
            null -> {}
        }
    }
}

/**
 * A URL's host, `www.` dropped, read as core's `site::host` reads it (so it agrees with [uniffi.plaintext_ffi.Core.loginsFor]):
 * a saved URL may leave out the scheme, and may hold what java.net.URI rejects (a space or `%` in its path, `_` in a name).
 * ponytail: java.net.IDN is IDNA 2003, core's is UTS 46: a saved Unicode name with ß, ς or a ZWNJ gets other punycode,
 * so its login looks like a sibling host's (a duplicate on save); core's `site::host` through the FFI is the upgrade.
 */
internal fun hostOf(url: String): String? {
    val u = url.trim()
    val scheme = u.substringBefore("://", "")
    var a = (if (Regex("[a-zA-Z][a-zA-Z0-9+.-]*").matches(scheme)) u.substring(scheme.length + 3) else u)
        .split('/', '?', '#', '\\').first().substringAfterLast('@')
    val port = a.substringAfterLast(':', "")
    val h = a.substringBeforeLast(':')
    if (port.isNotEmpty() && port.all { it in '0'..'9' } && (':' !in h || h.endsWith(']'))) a = h
    val ascii = if (a.startsWith('[')) a else runCatching { java.net.IDN.toASCII(a, java.net.IDN.ALLOW_UNASSIGNED) }.getOrNull()
        ?: a.takeIf { it.all { c -> c.code < 128 } && '%' !in it } ?: return null
    val host = ascii.lowercase().trimEnd('.')
    if (host.split('.').any { it.isEmpty() } || host.any { it.isWhitespace() }) return null
    return host.removePrefix("www.")
}

private fun row(context: Context, text: String) = RemoteViews(context.packageName, android.R.layout.simple_list_item_1).apply { setTextViewText(android.R.id.text1, text) }

private fun row(context: Context, title: String, username: String) = row(context, listOf(title, username).filter { it.isNotEmpty() }.joinToString(" · "))

/**
 * A dataset that fills [username], [password] and the one-time [code] into the form's fields for them, skipping empty
 * ones (a typed username stays). Null when there's nothing to fill: a login with no valid code on a code-only screen.
 */
@Suppress("DEPRECATION") // The Presentations/Field builders need API 33; these work on 29+.
fun dataset(context: Context, f: Form, title: String, username: String, password: String, code: String?): Dataset? {
    val values = listOf(f.username to username, f.password to password, f.code to code.orEmpty())
        .mapNotNull { (id, v) -> if (id != null && v.isNotEmpty()) id to v else null }
    if (values.isEmpty()) return null
    return Dataset.Builder(row(context, title, username)).apply { values.forEach { (id, v) -> setValue(id, AutofillValue.forText(v)) } }.build()
}

/**
 * Matches what's typed so far when it starts [s], so a saved login's row stays up while its username is typed,
 * as it did when the row held the username itself (a row with no value and no filter goes at the first letter).
 */
internal fun prefixes(s: String): Pattern = Pattern.compile(
    // By code point, so an emoji isn't split; the first 64 (nested groups recurse when compiled), past which anything typed matches.
    s.codePoints().toArray().let { cps -> cps.take(64).foldRight(if (cps.size > 64) ".*" else "") { c, rest -> "(?:${Pattern.quote(String(Character.toChars(c)))}$rest)?" } },
    Pattern.CASE_INSENSITIVE or Pattern.UNICODE_CASE or Pattern.DOTALL,
)

private const val LOGIN = "plaintext-fill:"

/** The data that pins a saved login's row to [target] and the login [ref], each part encoded so none holds the `/` between them. */
internal fun loginData(target: String, ref: ItemRef) = LOGIN + listOf(target, ref.account, ref.vault, ref.item).joinToString("/") { URLEncoder.encode(it, "UTF-8") }

/**
 * The site or app an Autofill authentication is for and the login it fills (null: the picker), from the data the service
 * pinned: a login's from [loginData], else the target itself. Null when it doesn't read as either.
 */
internal fun pinned(data: String): Pair<String, ItemRef?>? {
    if (!data.startsWith(LOGIN)) return data to null
    val p = data.removePrefix(LOGIN).split('/').map { runCatching { URLDecoder.decode(it, "UTF-8") }.getOrNull() ?: return null }
    return if (p.size == 4) p[0] to ItemRef(p[1], p[2], p[3]) else null
}

/**
 * The form an Autofill authentication is for, and the login its row pins (null: the picker). Null unless the screen's
 * structure (from the app that launched this; a made-up one mustn't crash it) is the target the service pinned in the
 * data, which that app can't replace (no FILL_IN_DATA), as it can the extras.
 */
@Suppress("DEPRECATION")
private fun Activity.autofillRequest(): Pair<Form, ItemRef?>? {
    val (target, ref) = intent.data?.toString()?.let(::pinned) ?: return null
    val form = runCatching { intent.getParcelableExtra<AssistStructure>(AutofillManager.EXTRA_ASSIST_STRUCTURE)?.let { Form.parse(this, it) } }.getOrNull()
    return if (form == null || form.ids.isEmpty() || form.target != target) null else form to ref
}

/** The login [ref] to fill into [form], or null when it's gone or no longer saved for the form's site or app. Only while unlocked. */
private fun loginDataset(context: Context, form: Form, ref: ItemRef): Dataset? {
    val core = context.model.core
    val s = core.loginsFor(form.target).firstOrNull { it.ref == ref && form.fills(it) } ?: return null
    return runCatching { core.fillLogin(ref.account, ref.vault, ref.item, form.target) }.getOrNull()?.let { dataset(context, form, s.title, it.username, it.password, it.code) }
}

/**
 * Hands [d] back to the system to fill, once. Ephemeral, so it doesn't take the tapped row's place in the session's
 * cached response, which the system shows again on a later focus without asking: after an auto-lock, that row still
 * asks Plaintext first. ponytail: the flag is Android 13's; on 10–12 the login just filled stays in the session (same
 * screen) after a lock, as it stays typed in the field, and its one-time code fills again unchanged once it's expired.
 * Nothing fixes that there short of filling with no row at all.
 */
@SuppressLint("InlinedApi") // A string constant: older versions ignore it.
private fun Activity.fillWith(d: Dataset) {
    setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, d).putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT_EPHEMERAL_DATASET, true))
    finish()
}

/**
 * Plaintext as the system's Autofill service. While locked it offers only "Unlock Plaintext", which
 * opens [AutofillActivity]; nothing secret leaves the app before that. Unlocked, it offers the logins
 * saved for this site or app (title and username only: each fills through [AutofillLoginActivity], which
 * checks the lock again, since the system re-offers a response later without asking), plus a search of every login.
 * A one-time code field (a 2FA step's) gets the current code of a login saved there, worked out only when its row is tapped.
 * The app being filled holds each row's IntentSender, so while unlocked it can fire one itself and get that login
 * without a tap: only one saved for that very app (or, from a listed browser signed with its key, for the site it asked about).
 * ponytail: apps match by package name only, as Bitwarden does; checking the signing certificate (Digital Asset Links) is the upgrade if a look-alike sideloaded app matters.
 */
class PlaintextAutofill : AutofillService() {
    /**
     * Mutable: the system adds the screen's structure to it. One per request, so an earlier form's still works.
     * The target is pinned in the data, which the app that launches it can't replace (no FILL_IN_DATA), so a
     * structure it makes up can't open the picker for another site: see [AutofillActivity].
     */
    private fun picker(request: Int, f: Form): IntentSender = PendingIntent.getActivity(
        this, request, Intent(this, AutofillActivity::class.java).setData(Uri.parse(f.target)),
        PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_MUTABLE,
    ).intentSender

    /** A saved login's row: [AutofillLoginActivity] fills it, pinned to the target and the login as [picker] pins the target. */
    private fun login(request: Int, f: Form, s: ItemSummary): IntentSender = PendingIntent.getActivity(
        this, request, Intent(this, AutofillLoginActivity::class.java).setData(Uri.parse(loginData(f.target, s.ref))),
        PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_MUTABLE,
    ).intentSender

    /** The session's screens, its own last and in order (earlier sessions' kept by [SaveInfo.FLAG_DELAY_SAVE] come first), each with its fill request's id. */
    private fun screens(contexts: List<FillContext>) = contexts.mapNotNull { c -> Form.parse(this, c.structure)?.let { c.requestId to it } }

    @Suppress("DEPRECATION")
    override fun onFillRequest(request: FillRequest, cancellationSignal: CancellationSignal, callback: FillCallback) {
        // The screen asked about is always the newest: an earlier one may be another site's. Null when it has no login field.
        val f = request.fillContexts.lastOrNull()?.let { Form.parse(this, it.structure) }
        val before = screens(request.fillContexts.dropLast(1))
        val r = FillResponse.Builder()
        // Nothing to fill on a form with only a new password: it may still be saved.
        val fills = f != null && f.ids.isNotEmpty()
        if (f != null && fills) {
            model.lockIfIdle()
            val locked = model.locked || model.outOfSight
            if (!locked && !f.unverified) model.core.loginsFor(f.target).filter { f.fills(it) }.take(5).forEach { s ->
                val username = if (s.hasUsername && s.kind == "login") s.subtitle else ""
                // Only the fields it fills: no code here, which would be stale by the time a cached row is tapped.
                r.addDataset(Dataset.Builder(row(this, s.title, username)).apply {
                    f.username?.let { setValue(it, null, prefixes(username)) }
                    if (s.hasPassword) f.password?.let { setValue(it, null) }
                    if (s.hasTotp) f.code?.let { setValue(it, null) }
                }.setAuthentication(login(request.id, f, s)).build())
            }
            // Both open the picker, which hands back one dataset (a dataset's authentication, not the response's: that one wants a whole response back).
            val open = if (locked) "Unlock Plaintext" else "Search Plaintext"
            r.addDataset(Dataset.Builder(row(this, open)).apply { f.ids.forEach { setValue(it, null) } }.setAuthentication(picker(request.id, f)).build())
        }
        val forms = before.map { it.second } + f
        val i = signIn(forms)
        val p = i?.let { forms[it] }?.takeIf { it.exact }
        // The current password when there is one (a sign-in, or a change-password form whose new one is saved), else the new one (sign-up).
        p?.let { p ->
            val pw = p.password ?: p.newPassword!!
            val type = SaveInfo.SAVE_DATA_TYPE_PASSWORD or (if (p.username != null || lent(before.take(i)) { recent(it) }.any { it.target == p.target && it.username != null }) SaveInfo.SAVE_DATA_TYPE_USERNAME else 0)
            // An earlier screen's fields are out of sight: with only those tracked, the session would end at once and hide a
            // save prompt already up for them. This screen's fields, still on screen, hold the save until it goes too. A
            // sanitizer that takes nothing keeps them out of the save: a code typed there is no change to an autofilled login.
            val here = if (p === f) emptyList() else listOfNotNull(request.fillContexts.last().focusedId, f?.username, f?.code).distinct() - setOf(pw, p.username, p.newPassword)
            val optional = (listOfNotNull(p.username, p.newPassword.takeIf { it != pw }) + here).toTypedArray()
            r.setSaveInfo(SaveInfo.Builder(type, arrayOf(pw)).apply {
                if (optional.isNotEmpty()) setOptionalIds(optional)
                if (here.isNotEmpty()) addSanitizer(TextValueSanitizer(Pattern.compile("(?!)"), ""), *here.toTypedArray())
            }.setFlags(SaveInfo.FLAG_SAVE_ON_ALL_VIEWS_INVISIBLE).build())
        }
        // A username on its own screen (the password comes on the next): kept for that screen's save, see [username].
        if (p == null && f != null && f.exact) f.username?.let { r.setSaveInfo(SaveInfo.Builder(SaveInfo.SAVE_DATA_TYPE_USERNAME, arrayOf(it)).setFlags(SaveInfo.FLAG_DELAY_SAVE).build()) }
        // Every screen with a username, not only those: a sign-in's own username then disagrees with a later screen's
        // code field taken for one, so that code is never lent alone.
        if (f != null && f.exact && f.username != null) {
            val now = SystemClock.elapsedRealtime()
            usernameScreens.values.removeAll { now - it >= LEND_MS }
            usernameScreens[request.id] = now
        }
        callback.onSuccess(if (fills || p != null) r.build() else null)
    }

    /** The person tapped Save in the system's prompt: the login opens in Plaintext's editor (after an unlock if locked). */
    override fun onSaveRequest(request: SaveRequest, callback: SaveCallback) {
        val (f, earlier) = saved(screens(request.fillContexts)) { recent(it) } ?: return callback.onFailure("Plaintext didn't find a password to save.")
        // A changed or new password is the one to keep; the current one tells which login it was.
        val password = f.newPasswordValue ?: f.passwordValue!!
        // Before the save is kept: a lock afterwards would drop it.
        model.lockIfIdle()
        // A passkey sheet's hand-off left waiting locks now, not once the editor opens (that lock would drop this save).
        model.takeHandOff(null)
        model.autofillSave = AutofillSave(f.target, f.label, username(f, earlier).orEmpty(), password, f.passwordValue.takeIf { f.newPasswordValue != null })
        val app = PendingIntent.getActivity(this, 1, Intent(this, MainActivity::class.java), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        callback.onSuccess(app.intentSender)
    }

    companion object {
        /** How long a username screen lends its username to a later password screen of the same site or app. */
        private const val LEND_MS = 10 * 60_000L

        /**
         * Screens with a username asked about (fill request id → when): the system keeps every [SaveInfo.FLAG_DELAY_SAVE]
         * screen of a task, so an old one would otherwise lend its username to a much later password page.
         * ponytail: in memory, so once the process dies nothing is lent and the person types the username in the editor.
         */
        private val usernameScreens = mutableMapOf<Int, Long>()

        private fun recent(request: Int) = usernameScreens[request]?.let { SystemClock.elapsedRealtime() - it < LEND_MS } == true
    }
}

/**
 * The screen whose password the save prompt keeps, as an index into the session's [screens] (oldest first, the one asked
 * about last, null when it didn't parse): the last one's own, else, on a later screen of the same site or app (a 2FA
 * code's; of any when the last didn't parse or has only a code field, which may be another host's), the newest earlier
 * one's. The system shows only the newest response's SaveInfo, and ends the session on a null response, so that later
 * screen names the sign-in's password again.
 */
internal fun signIn(screens: List<Form?>): Int? {
    val last = screens.lastOrNull()?.takeIf { (it.username ?: it.password ?: it.newPassword) != null }
    return screens.indexOfLast { it != null && (it.password ?: it.newPassword) != null && (last == null || it.target == last.target) }.takeIf { it >= 0 }
}

/** The [screens] (fill request id and form) that may lend a username: those asked about [recent]ly. */
internal fun lent(screens: List<Pair<Int, Form>>, recent: (Int) -> Boolean) = screens.filter { recent(it.first) }.map { it.second }

/**
 * The form a save keeps, from the session's [screens] (fill request id and form, oldest first): the newest with a
 * password typed in, since a later screen (a 2FA code's, say) may have none. With the screens before it that may lend
 * it a username (see [lent], [username]); never a later one, whose code field may pass for a username.
 */
internal fun saved(screens: List<Pair<Int, Form>>, recent: (Int) -> Boolean): Pair<Form, List<Form>>? {
    val i = screens.indexOfLast { (_, f) -> f.passwordValue != null || f.newPasswordValue != null }
    return if (i < 0) null else screens[i].second to lent(screens.take(i), recent)
}

/**
 * The username for [f]: its own, else, when it has no username field, the one typed on an [earlier] screen of
 * the same site or app (a sign-in that asks for the username first; [SaveInfo.FLAG_DELAY_SAVE] keeps that screen).
 * Only when those screens agree on one: with two recent usernames there's no telling which goes with this password.
 * Never for a change-password form: its current password tells the login apart (see [Model.openAutofillSave]).
 */
internal fun username(f: Form, earlier: List<Form>): String? {
    // A sign-up's password and its confirmation aren't a change.
    if (f.username != null || (f.passwordValue != null && f.newPasswordValue != null && f.passwordValue != f.newPasswordValue)) return f.usernameValue
    return earlier.filter { it.target == f.target }.mapNotNull { it.usernameValue }.distinct().singleOrNull()
}

/**
 * What a save does with [same], the logins saved for its site with its username (`urls` and `password` of each): null
 * when one already has this password, else the login to update (none: a new one) and whether it's a sibling host's.
 * A site's logins include its sibling hosts' (staging and prod can share a username): one saved for this very host is
 * the one to check and update. A sibling's only when there's none and the form's current password is that login's (a
 * change of that very password); it then gets this host too. Else a new login: staging's password never replaces prod's.
 */
internal fun <T> saveInto(s: AutofillSave, same: List<T>, urls: (T) -> List<String>, password: (T) -> String): Pair<T?, Boolean>? {
    val host = hostOf(s.target)
    val exact = same.filter { l -> host != null && urls(l).any { hostOf(it) == host } }
    if (exact.ifEmpty { same }.any { password(it) == s.password }) return null
    // A change-password form without a username: the login with its current password, not any other with no username.
    if (exact.isNotEmpty()) return (exact.firstOrNull { s.old != null && password(it) == s.old } ?: exact.first()) to false
    return same.firstOrNull { s.old != null && password(it) == s.old } to true
}

/** A login the system's Autofill asked Plaintext to save. */
data class AutofillSave(val target: String, val title: String, val username: String, val password: String, val old: String? = null)

/**
 * A saved login's row tapped: fills it at once while unlocked, with no window of its own (Theme.NoDisplay), else hands
 * over to [AutofillActivity] to unlock first (or to pick another login when this one is gone).
 */
class AutofillLoginActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val (form, ref) = autofillRequest() ?: return finish()
        // The service's own check: the idle timer doesn't tick while the process is frozen, and this never starts (no foregrounded()).
        model.lockIfIdle()
        if (ref != null && !model.locked && !model.outOfSight) loginDataset(this, form, ref)?.let { return fillWith(it) }
        startActivity(Intent(this, AutofillActivity::class.java).setData(intent.data).putExtras(intent).addFlags(Intent.FLAG_ACTIVITY_FORWARD_RESULT))
        finish()
    }
}

/** Unlocks if needed, then fills the login whose row was tapped, or lets the person pick one. */
class AutofillActivity : UnlockingActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val (form, ref) = autofillRequest() ?: return finish()
        unlockThen {
            val login = remember { ref?.let { loginDataset(this@AutofillActivity, form, it) } }
            if (login != null) LaunchedEffect(Unit) { fillWith(login) }
            else Picker(form) { title, username, password, code ->
                dataset(this@AutofillActivity, form, title, username, password, code)?.let(::fillWith)
                    ?: model.say("${title.ifEmpty { "This login" }} has nothing to fill here.")
            }
        }
    }
}

/**
 * A Plaintext screen another app's request opens (Autofill's picker, a passkey): secure, unlocks first, and counts as
 * Plaintext in sight for auto-lock, as the app's own screen does.
 */
open class UnlockingActivity : FragmentActivity() {
    /** Shows [unlocked] once Plaintext is unlocked, after its lock screen when it's locked; [handoff]: see [Model.handOff]. */
    protected fun unlockThen(handoff: String? = null, unlocked: @Composable () -> Unit) {
        if (!BuildConfig.DEBUG) window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        enableEdgeToEdge()
        // Not while an unlock or sign-in waits on its security key in the browser: this screen's lock would cancel it.
        if (model.external && model.keyPage != null) {
            Toast.makeText(this, "Finish signing in to Plaintext first.", Toast.LENGTH_LONG).show()
            return finish()
        }
        // Asked while out of sight (see [Model.outOfSight]): it locks now, so the person unlocks first.
        val handed = model.takeHandOff(handoff)
        if (model.outOfSight && !handed) model.lock()
        setContent {
            PlaintextTheme {
                val model = LocalContext.current.model
                Box(Modifier.fillMaxSize().background(P.bg)) {
                    when {
                        model.known.isEmpty() -> Screen("Plaintext", onBack = ::finish, close = true) { m ->
                            Text("Open Plaintext and sign in first.", color = P.fg, modifier = m.padding(16.dp))
                        }
                        model.locked -> UnlockScreen()
                        else -> unlocked()
                    }
                    Banner()
                    ToastBar()
                }
            }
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

    // Back from a permission dialog (the camera's, for the Emergency Kit), which never stops the activity.
    override fun onResume() {
        super.onResume()
        model.external = false
    }

    override fun onStop() {
        super.onStop()
        model.backgrounded(isChangingConfigurations)
    }
}

@Composable
private fun Picker(form: Form, fill: (title: String, username: String, password: String, code: String?) -> Unit) {
    val context = LocalContext.current
    val model = context.model
    val activity = context as FragmentActivity
    var query by rememberSaveable { mutableStateOf("") }
    var other by remember { mutableStateOf<ItemSummary?>(null) }
    val saved = remember(model.version) { model.core.loginsFor(form.target).filter { form.fills(it) } }
    val found = remember(model.version, query) {
        if (query.isBlank()) emptyList() else model.core.items(null, null, query, false).filter { form.fills(it) && saved.none { s -> s.ref == it.ref } }
    }

    fun pickSaved(s: ItemSummary) = runCatching { model.core.fillLogin(s.accountId, s.vaultId, s.id, form.target) }
        .onSuccess { fill(s.title, it.username, it.password, it.code) }.onFailure { model.show(it) }

    /** A login not saved for this site or app: fill it once, or also add the site or app to it. */
    fun pickOther(s: ItemSummary, remember: Boolean) = model.act("autofill/${s.ref.key}") {
        val d = model.call { it.item(s.accountId, s.vaultId, s.id) }
        val code = totpCode(d.totp)?.code
        // A code-only screen and a login whose code doesn't work: nothing to fill, so it isn't remembered for this site either.
        if (form.username == null && form.password == null && code == null) return@act model.say("${s.title.ifEmpty { "This login" }} has no one-time code to fill.")
        if (remember) {
            d.urls = d.urls + form.target
            model.call { it.putItem(s.accountId, s.vaultId, s.id, d) }
        }
        fill(s.title, d.username, d.password, code)
    }

    Screen("Fill into ${form.shown}", onBack = activity::finish, close = true) { m ->
        Column(m.fillMaxSize().imePadding(), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(Modifier.widthIn(max = 640.dp).fillMaxWidth()) {
                Field("Search all logins", query, { query = it }, Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                LazyColumn(Modifier.fillMaxWidth()) {
                    if (saved.isEmpty() && query.isBlank()) item {
                        val what = if (form.username == null && form.password == null) "No login with a one-time code is" else "Nothing is"
                        Text("$what saved for ${form.shown} yet. Search to fill another login.", color = P.muted, modifier = Modifier.padding(16.dp))
                    }
                    // On an unverified page the app's own logins are still listed, but each asks first, naming the page.
                    items(saved, key = { it.ref.key }) { s -> ItemRow(s) { if (form.unverified) other = s else pickSaved(s) } }
                    if (found.isNotEmpty()) item {
                        Text("Other logins", color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(16.dp, 12.dp, 16.dp, 4.dp))
                    }
                    items(found, key = { "o/" + it.ref.key }) { s -> ItemRow(s) { other = s } }
                }
            }
        }
    }

    other?.let { s ->
        val writable = form.exact && model.vault(s.accountId, s.vaultId)?.role.let { it != null && it != uniffi.plaintext_ffi.Role.READER }
        AlertDialog(
            onDismissRequest = { other = null },
            title = { Text("Fill ${s.title.ifEmpty { "this login" }}?") },
            text = { Text(if (form.unverified) "This is a web page inside an app, ${form.shown}, and Plaintext can't check its address. Fill it only if this is where you use it." else "It isn't saved for ${form.shown}. Fill it only if this is where you use it.") },
            confirmButton = {
                if (writable) TextButton(onClick = { other = null; pickOther(s, true) }) { Text("Fill and remember") }
                TextButton(onClick = { other = null; pickOther(s, false) }) { Text("Fill once") }
            },
            dismissButton = { TextButton(onClick = { other = null }) { Text("Cancel") } },
        )
    }
}
