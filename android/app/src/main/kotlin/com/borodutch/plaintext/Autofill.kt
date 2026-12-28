package com.borodutch.plaintext

import android.annotation.SuppressLint
import android.app.Activity
import android.app.PendingIntent
import android.app.assist.AssistStructure
import android.content.Context
import android.content.Intent
import android.content.IntentSender
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.os.SystemClock
import android.service.autofill.AutofillService
import android.service.autofill.Dataset
import android.service.autofill.FillCallback
import android.service.autofill.FillContext
import android.service.autofill.FillRequest
import android.service.autofill.FillResponse
import android.service.autofill.InlinePresentation
import android.service.autofill.SaveCallback
import android.service.autofill.SaveInfo
import android.service.autofill.SaveRequest
import android.service.autofill.TextValueSanitizer
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.autofill.AutofillValue
import android.widget.RemoteViews
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.autofill.inline.UiVersions
import androidx.autofill.inline.v1.InlineSuggestionUi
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
import uniffi.plaintext_ffi.ProfileField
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
    val shown get() = shown(target, label)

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
            // [login]: it's a login's password, whatever it's marked as ([loginPassword]).
            fun walk(n: AssistStructure.ViewNode, domain: String?, scheme: String?, login: Boolean) {
                val (d, sch) = if (!n.webDomain.isNullOrEmpty()) n.webDomain to n.webScheme else domain to scheme
                if (n.autofillId != null && n.autofillType == View.AUTOFILL_TYPE_TEXT && n.visibility == View.VISIBLE) {
                    fields.add(kind(n).let { if (it == Kind.NewPassword && login) Kind.Password else it }, F(n, d, sch))
                }
                val children = List(n.childCount) { n.getChildAt(it) }
                val tags = if (n.htmlInfo != null) children.map { tag(it) } else emptyList()
                val pw = loginPassword(tag(n), tags)
                children.forEachIndexed { i, c -> walk(c, d, sch, pw != null && tags[i] === pw) }
            }
            for (i in 0 until s.windowNodeCount) walk(s.getWindowNodeAt(i).rootViewNode, null, null, false)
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
            val (target, label, unverified) = place(context, pkg, main.domain, main.scheme)
            val app = target.startsWith("androidapp://")
            fun text(f: F?) = f?.node?.autofillValue?.takeIf { it.isText }?.textValue?.toString()?.takeIf { it.isNotEmpty() }
            return Form(
                target, label, user?.node?.autofillId, pass?.node?.autofillId, text(user), text(pass),
                newPass?.node?.autofillId, text(newPass), !unverified && (app || main.scheme != null), code?.node?.autofillId, unverified,
            )
        }

        /**
         * The [target] of a field in the page [domain] (null: the app's own views), the name it's shown by, and whether
         * it's a web page inside an app that isn't a known browser (see [unverified]).
         */
        internal fun place(context: Context, pkg: String, domain: String?, scheme: String?): Triple<String, String, Boolean> {
            val target = target(pkg, domain, scheme, domain != null && Browsers.trusted(context, pkg))
            val app = target.startsWith("androidapp://")
            // ponytail: a page in an app that isn't a known browser gets the picker only; checking the app's Digital
            // Asset Links for the page's domain would let an app's own web sign-in fill in one tap again.
            val unverified = app && domain != null
            val label = if (unverified) t("{site} in {app}", "site" to domain!!.removePrefix("www."), "app" to appLabel(context, pkg)) else if (app) appLabel(context, pkg) else domain!!.removePrefix("www.")
            return Triple(target, label, unverified)
        }

        private val USERISH = Regex("user|mail|login|account|e-mail|phone", RegexOption.IGNORE_CASE)
        private val PASSISH = Regex("pass|pw|senha|contrase|clave|kennwort|wachtwoord|haslo|parol|secret|mdp|heslo|jelszo|sifre|losen|salasana|adgangskode|(^|[^a-z])pin([^a-z]|$)", RegexOption.IGNORE_CASE)
        internal val NEWISH = Regex("new|confirm|repeat|retype", RegexOption.IGNORE_CASE)
        private val SEARCHISH = Regex("(^|[^a-z])(search|query)|(^|[^a-z0-9])q([^a-z0-9]|$)", RegexOption.IGNORE_CASE)

        /** A page's field that takes a username, whatever it's marked as: some mark it `new-password` too, to keep autofill out. */
        internal fun userField(t: Tag): Boolean {
            val named = camel("${t.attrs["name"]} ${t.attrs["id"]}")
            return t.crowd != "PASSWORD" && t.crowd !in NEW_CROWD && !PASSISH.containsMatchIn(named) && !searchish(named) &&
                (t.type == "email" || t.type in setOf("text", "tel", "") && USERISH.containsMatchIn(named))
        }

        /** camelCase as words. */
        internal fun camel(s: String) = s.replace(Regex("([a-z])([A-Z])"), "$1 $2")

        /** A search box, never a username: `q` is the usual name of one on the web. camelCase words count (`etSearch`). */
        internal fun searchish(s: String) = SEARCHISH.containsMatchIn(camel(s))

        /**
         * A field for a one-time code, by its Autofill hints or its html `autocomplete`, whatever its input type (often a
         * number). Not the per-digit hints (`smsOTPCode1`…); a page's per-digit boxes all marked so are left out by [Fields].
         */
        internal fun codeish(hints: List<String>, autocomplete: String?) =
            hints.any { it.lowercase() in CODE_HINTS } || autocomplete.orEmpty().lowercase().split(' ').contains("one-time-code")

        private val CODE_HINTS = setOf("smsotpcode", "2faappotpcode", "one-time-code")

        private fun attributes(n: AssistStructure.ViewNode) = n.htmlInfo?.attributes.orEmpty().associate { it.first.lowercase() to it.second.orEmpty() }

        /** Chrome gives a field's `autocomplete` and placeholder only as its hints and its hint. */
        private fun tag(n: AssistStructure.ViewNode) = Tag(
            n.htmlInfo?.tag.orEmpty().lowercase(),
            mapOf("placeholder" to n.hint.orEmpty(), "autocomplete" to n.autofillHints.orEmpty().joinToString(" ")) + attributes(n), n.visibility == View.VISIBLE,
        )

        private fun kind(n: AssistStructure.ViewNode): Kind? {
            val hints = n.autofillHints.orEmpty().map { it.lowercase() }
            val a = attributes(n)
            // A card's field (a security code in a password box) is never a login's.
            if (profileToken(hints, a["autocomplete"]) in CARD_TOKENS) return null
            // One box per digit marked on the first box only (maxlength 1): left alone, as the whole code doesn't fit in it.
            if (codeish(hints, a["autocomplete"])) return Kind.Code.takeIf { (a["maxlength"]?.toIntOrNull() ?: n.maxTextLength) !in 1..5 }
            // A new password (autocomplete="new-password", the newPassword hint, or a field named so) is never filled with
            // a saved one, unless only its mark says it's new, in a login's form ([loginPassword]).
            val new = hints.any { "new" in it && "password" in it } || "new-password" in a["autocomplete"].orEmpty().lowercase() ||
                NEWISH.containsMatchIn(if (n.htmlInfo != null) "${a["name"]} ${a["id"]}" else "${n.idEntry} ${n.hint}")
            val password = if (new) Kind.NewPassword else Kind.Password
            if (hints.any { "password" in it }) return if (new && n.htmlInfo != null && userField(tag(n))) Kind.Username else password
            if ("username" in hints) return Kind.MarkedUsername
            if (hints.any { "email" in it }) return Kind.Username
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

/** An html element of a page's form as its browser describes it: its tag and attributes, and whether the person can see it. */
internal class Tag(val name: String, val attrs: Map<String, String>, val shown: Boolean = true) {
    val type get() = attrs["type"].orEmpty().lowercase()
    /** What Chrome's users typed in the field: PASSWORD in a login's. */
    val crowd get() = attrs["crowdsourcing-autofill-hints"].orEmpty()
}

// The extension's words (fields.js `signingUp`, `signsIn`, `newPassword`), kept the same but for how an address says it (`newpassword`, `password/change`).
private val UP = Regex(
    "sign ?up|register|create|join|subscribe|newsletter|registrier|erstellen|inscri|créer|abonn|regist|crear|criar|suscrib|assinar|iscriviti|crea |aanmaken|abonneer|zarejestruj|utwórz|załóż|subskryb|регистр|создать|подпис|реєстр|створити|підпис",
    RegexOption.IGNORE_CASE,
)
private val IN = Regex(
    "(?<!\\p{L})((sign|log) ?(in|on)|anmelden|einloggen|anmeldung|se connecter|connexion|iniciar sesi[oó]n|acceder|iniciar sessão|entrar|accedi|accesso|inloggen|aanmelden|zaloguj|logowanie|войти|вход|увійти|вхід)(?!\\p{L})",
    RegexOption.IGNORE_CASE,
)
private val CHOOSES = Regex(
    "reset|recover|forgot|(new|choose|create|set|change|update)[ /]?(a |your ?)*(new )?password|password/new|password[ /]?(change|update|edit)|zurücksetzen|vergessen|neues passwort|oubli|réinitialis|nouveau mot|olvid|restablec|nueva contrase|esquec|redefinir|nova senha|dimenticat|reimposta|nuova password|vergeten|nieuw wachtwoord|zapomnia|nowe hasło|забыл|сброс|новый пароль|забул|скинути|новий пароль",
    RegexOption.IGNORE_CASE,
)

/** What Chrome's users type in a new password's field, whatever its type. */
private val NEW_CROWD = setOf("NEW_PASSWORD", "PROBABLY_NEW_PASSWORD", "ACCOUNT_CREATION_PASSWORD", "CONFIRMATION_PASSWORD")

/** "Already a member. Log in", around a sign-up's fields. */
private val ALREADY = Regex("already|have an account|bereits|déjà|\\bya (tienes|eres)|já (tem|é)|\\bgià\\b|\\bal een\\b|masz już|(?<!\\p{L})(уже|вже)(?!\\p{L})", RegexOption.IGNORE_CASE)

/** "Back to login", around a reset's fields; not a login's "Welcome back to Acme". */
private val BACK = Regex("(?<!welcome )\\b(back|return) to|zurück zu|retour|volver|voltar|\\btorna|terug naar|wróć|назад|вернуться|повернутися", RegexOption.IGNORE_CASE)

/** An address under the login's own where a new account gets its first password: `/login/activate`. */
private val FIRST = Regex("/(activat|invit|enrol|first ?time|new ?user|(set ?)?initial)", RegexOption.IGNORE_CASE)

/**
 * The password of a page's [form] that signs in, so it's a login's though it's marked as a new one, as some sites do to
 * keep browsers' own autofill out (TikTok): the only one of the form, with nothing about signing up or choosing one (the
 * extension's `loginAnyway`). Null for none; another field so marked, such as the username, is never it. A browser gives
 * Autofill no title, heading, button text or path of the page, so this goes by what it does give:
 * - Chrome: what its users typed in that field (`crowdsourcing-autofill-hints`: PASSWORD for a login's), the form's
 *   name, and its fields' labels. A hidden field's is the page's text around it, where a login may say that it signs in.
 * - Firefox: the attributes of the form (where it's sent) and of its button.
 * A visible field's own words never say it signs in: "login" is often a username's, in a sign-up too.
 * ponytail: Chrome knows a form by its name and its fields' names, so a site whose sign-up has the very same ones as its
 * login, and no word that says so, is taken for it. Only the page's own words could tell them apart.
 */
internal fun loginPassword(form: Tag, inner: List<Tag>): Tag? {
    val submits = setOf("submit", "image")
    // Not a button that shows the password or leads to "Forgot password".
    val buttons = inner.filter { it.name == "button" && it.type in submits + "" || it.name == "input" && it.type in submits }
    val (fields, hidden) = inner.filter { it.name == "input" && it.type !in submits }.partition { it.shown }
    val pw = fields.singleOrNull { it.type == "password" } ?: return null
    if (pw.crowd !in setOf("", "NO_SERVER_DATA", "PASSWORD")) return null
    // A new password in any other field, which may show it as text.
    if (fields.any { f ->
            Form.NEWISH.containsMatchIn("${f.attrs["name"]} ${f.attrs["id"]}") || f.crowd in NEW_CROWD ||
                f !== pw && "new-password" in f.attrs["autocomplete"].orEmpty().lowercase() && !Form.userField(f)
        }) return null
    val around = hidden.mapNotNull { it.attrs["label"]?.take(1000) }
    val all = (buttons + fields + form).flatMap(::says) + around
    if (all.any { UP.containsMatchIn(it) || CHOOSES.containsMatchIn(it) } || around.any { ALREADY.containsMatchIn(it) } || says(form).any { FIRST.containsMatchIn(it.substringBefore('?').substringBefore('#')) }) return null
    // An address says it signs in only by its path, not by where it goes next. Up to a question: "Got an account? Sign in" is a sign-up's.
    val signs = (buttons + form).flatMap(::says).map { it.substringBefore('?').substringBefore('#') } + around.filterNot { BACK.containsMatchIn(it) }.map { it.substringBefore('?') }
    return pw.takeIf { it.crowd == "PASSWORD" || signs.any { IN.containsMatchIn(it) } }
}

/** What an element's attributes say, as words: `login-form`, `sign_in`, an action without its site. Cut short: a page can send any length. */
private fun says(t: Tag) = t.attrs.filterKeys { it in setOf("name", "id", "label", "aria-label", "title", "placeholder", "action") || TEST_ID.matches(it) }
    .map { (k, v) -> v.take(1000).let { if (k == "action") it.replace(Regex("^\\s*(\\w+:)?//[^/?#]*"), "") else it } }
    .map { Form.camel(it).replace(Regex("[_\\-.\\[\\]]+"), " ") }

/** `data-testid`, `data-e2e`…: what a site's own tests call an element (TikTok's `login-button`). */
private val TEST_ID = Regex("data-(test|e2e|qa|cy|uia).*")

/** [label] as shown when asking what to fill: an app also by its package, since any app can call itself "Google". */
internal fun shown(target: String, label: String) = target.removePrefix("androidapp://").let { pkg -> if (pkg == target || pkg == label) label else "$label ($pkg)" }

/** The html `autocomplete` tokens a card fills, and an identity (the extension's, `extension/lib/fields.js`). */
internal val CARD_TOKENS = setOf("cc-name", "cc-given-name", "cc-family-name", "cc-number", "cc-csc", "cc-exp", "cc-exp-month", "cc-exp-year", "cc-type")
internal val IDENTITY_TOKENS = setOf(
    "name", "given-name", "additional-name", "family-name", "email", "tel", "organization", "street-address", "address-line1", "address-line2",
    "address-level2", "address-level1", "postal-code", "country", "country-name",
)

/** What a card fills besides [CARD_TOKENS]: its holder's name and its billing address (fields.js `BILLING`). */
private val NAME_TOKENS = setOf("name", "given-name", "family-name")
private val BILLING_TOKENS = NAME_TOKENS + setOf(
    "street-address", "address-line1", "address-line2", "address-level2", "address-level1", "postal-code", "country", "country-name",
)

/**
 * Which of a screen's fields take the name and address of a card's holder: each one's token, whether it says it's for
 * [shipping][ProfileMark.shipping], which may be somebody else's, and whether it holds text already. A name, and an
 * address, goes in whole or not at all, so one the person began stays theirs (fields.js `holder`).
 */
internal data class ProfileMark(val token: String, val shipping: Boolean, val held: Boolean)
internal fun holderFields(fields: List<ProfileMark>): List<Boolean> {
    fun takes(f: ProfileMark) = f.token in BILLING_TOKENS && !f.shipping
    fun begun(names: Boolean) = fields.any { takes(it) && it.held && (it.token in NAME_TOKENS) == names && !it.token.startsWith("country") }
    val (name, address) = begun(true) to begun(false)
    return fields.map { takes(it) && !(if (it.token in NAME_TOKENS) name else address) }
}

/** Android's Autofill hints (View.AUTOFILL_HINT_*, androidx HintConstants), lower case, as the tokens they stand for. */
private val PROFILE_HINTS = mapOf(
    "creditcardnumber" to "cc-number", "creditcardsecuritycode" to "cc-csc", "creditcardexpirationdate" to "cc-exp",
    "creditcardexpirationmonth" to "cc-exp-month", "creditcardexpirationyear" to "cc-exp-year",
    "name" to "name", "personname" to "name", "persongivenname" to "given-name", "personmiddlename" to "additional-name", "personfamilyname" to "family-name",
    "emailaddress" to "email", "phone" to "tel", "phonenumber" to "tel", "phonenational" to "tel",
    "postaladdress" to "street-address", "streetaddress" to "address-line1", "extendedaddress" to "address-line2",
    "addresslocality" to "address-level2", "addressregion" to "address-level1", "addresscountry" to "country", "postalcode" to "postal-code",
)

/** autocomplete's words that only say which one (a section, shipping or billing, home or work) or the channel. */
private val QUALIFIERS = Regex("section-.*|shipping|billing|home|work|mobile|fax|pager|webauthn")

/**
 * What of a card or an identity a field takes, as the html `autocomplete` token (`cc-number`, `postal-code`), from its
 * Autofill [hints] (Android's, or the tokens a browser passes on) or its [autocomplete] attribute; null for none.
 * ponytail: marked fields only; the extension also guesses from a field's name and label (fields.js `classify`),
 * which a port to core would bring here too.
 */
internal fun profileToken(hints: List<String>, autocomplete: String?): String? {
    fun of(words: List<String>): String? {
        val w = words.map { it.lowercase() }.filter { it.isNotEmpty() && !QUALIFIERS.matches(it) }
        return w.firstNotNullOfOrNull { PROFILE_HINTS[it] ?: (if (it == "tel-national") "tel" else it).takeIf { t -> t in CARD_TOKENS || t in IDENTITY_TOKENS } }
    }
    return of(hints.flatMap { it.split(' ') }) ?: of(autocomplete.orEmpty().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() && !QUALIFIERS.matches(it) }.takeLast(1))
}

/**
 * The fields of a screen a card or an identity fills, each with what it takes: only those in the page (or frame) of
 * the field in focus, so a fill can't reach another site's frame. [kinds]: what it has fields for, as the extension
 * offers them: a card for a card's number (only in an app's own views or an https page), an identity for two of its fields.
 * [holder]: those a card fills with its holder's name and address ([holderFields]).
 */
class Profiles(val target: String, val label: String, val secure: Boolean, val fields: List<Pair<AutofillId, ProfileField>>, private val holder: Set<AutofillId>) {
    fun of(kind: String) = fields.filter { if (kind == "card") it.second.token in CARD_TOKENS || it.first in holder else it.second.token in IDENTITY_TOKENS }

    val kinds get() = listOfNotNull(
        "card".takeIf { secure && of("card").any { it.second.token == "cc-number" } },
        "identity".takeIf { of("identity").map { it.second.token }.toSet().size >= 2 },
    )

    val shown get() = shown(target, label)

    companion object {
        fun parse(context: Context, s: AssistStructure): Profiles? {
            val pkg = s.activityComponent.packageName
            if (pkg == context.packageName) return null
            class F(val node: AssistStructure.ViewNode, val domain: String?, val scheme: String?, val token: String, val winW: Int, val winH: Int)
            val found = mutableListOf<F>()
            var focus: Pair<String?, String?>? = null
            var winW = 0
            var winH = 0
            fun walk(n: AssistStructure.ViewNode, domain: String?, scheme: String?) {
                val (d, sch) = if (!n.webDomain.isNullOrEmpty()) n.webDomain to n.webScheme else domain to scheme
                if (n.isFocused) focus = d to sch
                val type = n.autofillType == View.AUTOFILL_TYPE_TEXT || n.autofillType == View.AUTOFILL_TYPE_LIST
                if (n.autofillId != null && type && n.visibility == View.VISIBLE && n.isEnabled && (d == null || n.alpha > 0f)) {
                    val a = n.htmlInfo?.attributes.orEmpty().associate { it.first.lowercase() to it.second.orEmpty() }
                    profileToken(n.autofillHints.orEmpty().toList(), a["autocomplete"])?.let { found += F(n, d, sch, it, winW, winH) }
                }
                for (i in 0 until n.childCount) walk(n.getChildAt(i), d, sch)
            }
            for (i in 0 until s.windowNodeCount) s.getWindowNodeAt(i).let { w ->
                winW = w.width
                winH = w.height
                walk(w.rootViewNode, null, null)
            }
            // On a web page, only fields the person can see, as the extension's `seen`: 8 css px or more and in the window,
            // not a tiny one or one moved out of it that the page slips in to collect more. (An app's own views aren't
            // checked: Flutter gives every field but the focused one no size.) Chrome places its fields in the window in
            // px; GeckoView (Firefox) puts each at 0,0 and sizes it in css px.
            // ponytail: the field's own box against the window; no cover, clip or opacity check (browsers pass no alpha),
            // and on Firefox no position, so a field moved off-screen there still counts, as does a 0-size one, which
            // GeckoView reports at the page's full size.
            val gecko = found.filter { it.domain != null }.all { it.node.left == 0 && it.node.top == 0 }
            val min = if (gecko) 8 else (8 * context.resources.displayMetrics.density).toInt()
            found.removeAll { f ->
                val n = f.node
                f.domain != null && !(n.width >= min && n.height >= min && (gecko ||
                    n.left + n.width >= min && n.top + n.height >= min && n.left <= f.winW - min && n.top <= f.winH - min))
            }
            // The focused field's page, else the only one with such fields.
            val (domain, scheme) = focus ?: found.map { it.domain to it.scheme }.distinct().singleOrNull() ?: return null
            val here = found.filter { it.domain == domain }.ifEmpty { return null }
            val (target, label, _) = Form.place(context, pkg, domain, scheme)
            val holder = holderFields(here.map { f ->
                val says = f.node.autofillHints.orEmpty().toList() + f.node.htmlInfo?.attributes.orEmpty().filter { it.first.lowercase() == "autocomplete" }.map { it.second.orEmpty() }
                ProfileMark(f.token, says.any { it.lowercase().split(' ').contains("shipping") }, f.node.autofillType == View.AUTOFILL_TYPE_TEXT && !f.node.text.isNullOrBlank())
            })
            return Profiles(target, label, domain == null || scheme == "https", here.map { f ->
                val n = f.node
                val a = n.htmlInfo?.attributes.orEmpty().associate { it.first.lowercase() to it.second.orEmpty() }
                val list = n.autofillType == View.AUTOFILL_TYPE_LIST
                val area = n.htmlInfo?.tag == "textarea" || (n.htmlInfo == null && n.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0)
                n.autofillId!! to ProfileField(
                    f.token, if (list) "select" else if (area) "textarea" else "input", a["type"].orEmpty(), a["placeholder"] ?: n.hint.orEmpty(),
                    // Chrome's 524288 means no limit, as the extension's -1.
                    (a["maxlength"]?.toIntOrNull() ?: n.maxTextLength).takeIf { it < 524288 } ?: -1, if (list) n.autofillOptions.orEmpty().map { it.toString() } else emptyList(),
                )
            }, here.filterIndexed { i, _ -> holder[i] }.map { it.node.autofillId!! }.toSet())
        }
    }
}

/** [MarkedUsername]: a field the app or browser itself marks as the username (the Autofill hint). */
internal enum class Kind { Username, MarkedUsername, Password, NewPassword, Text, Code }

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
            // Wherever it sits: Firefox lists a page's password before its username.
            Kind.MarkedUsername -> if (user == null || user === lastText && afterPassword) user = f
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

private fun row(context: Context, text: String) = RemoteViews(context.packageName, R.layout.autofill_row).apply { setTextViewText(R.id.autofill_row_text, text) }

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
private const val PROFILE = "plaintext-profile:"

/** The data that pins a card's or an identity's row to [target] and the [kind] it lists. */
internal fun profileData(target: String, kind: String) = PROFILE + kind + "/" + URLEncoder.encode(target, "UTF-8")

/** The target and kind from [profileData], or null. */
internal fun profilePinned(data: String): Pair<String, String>? {
    val (kind, target) = data.removePrefix(PROFILE).takeIf { it != data }?.split('/', limit = 2)?.takeIf { it.size == 2 } ?: return null
    return (runCatching { URLDecoder.decode(target, "UTF-8") }.getOrNull() ?: return null) to kind
}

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

    /**
     * A card's or an identity's row: [AutofillProfileActivity] lists them, pinned to the page or app and the kind as
     * [picker] pins the target.
     */
    private fun profilePicker(request: Int, p: Profiles, kind: String): IntentSender = PendingIntent.getActivity(
        this, request, Intent(this, AutofillProfileActivity::class.java).setData(Uri.parse(profileData(p.target, kind))),
        PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_MUTABLE,
    ).intentSender

    /**
     * The keyboard's chip for the [i]th row (Android 11+, when the keyboard asks for them), null past its limit or for a
     * style we can't draw. A row without one isn't shown while the keyboard shows chips (no dropdown then), so the last
     * chip always goes to unlock or search, which reaches the rest. Long-pressing a chip opens Plaintext.
     */
    private fun chip(request: FillRequest, i: Int, title: String, subtitle: String): InlinePresentation? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R || !model.vault.inlineAutofill) return null
        val ask = request.inlineSuggestionsRequest ?: return null
        val specs = ask.inlinePresentationSpecs
        if (i >= ask.maxSuggestionCount || specs.isEmpty()) return null
        val spec = specs[minOf(i, specs.size - 1)]
        if (UiVersions.INLINE_UI_VERSION_1 !in UiVersions.getVersions(spec.style)) return null
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val ui = InlineSuggestionUi.newContentBuilder(open).setTitle(title).setStartIcon(Icon.createWithResource(this, R.drawable.ic_chip))
        if (subtitle.isNotEmpty()) ui.setSubtitle(subtitle)
        return InlinePresentation(ui.build().slice, spec, false)
    }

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
        // The keyboard's chips: as many logins as it has room for, keeping one for unlock or search.
        val room = (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && model.vault.inlineAutofill) request.inlineSuggestionsRequest?.maxSuggestionCount else null) ?: 0
        // The keyboard's chips the login rows take, so a card's or an identity's on the same field comes after them.
        var loginChips = 0
        if (f != null && fills) {
            model.lockIfIdle()
            val locked = model.locked || model.outOfSight
            val logins = if (!locked && !f.unverified) model.core.loginsFor(f.target).filter { f.fills(it) }.take(5) else emptyList()
            loginChips = minOf(logins.size, room - 1) + 1
            logins.forEachIndexed { i, s ->
                val username = if (s.hasUsername && s.kind == "login") s.subtitle else ""
                // Only the fields it fills: no code here, which would be stale by the time a cached row is tapped.
                r.addDataset(Dataset.Builder(row(this, s.title, username)).apply {
                    f.username?.let { setValue(it, null, prefixes(username)) }
                    if (s.hasPassword) f.password?.let { setValue(it, null) }
                    if (s.hasTotp) f.code?.let { setValue(it, null) }
                    if (i < room - 1) chip(request, i, s.title, username)?.let { setInlinePresentation(it) }
                }.setAuthentication(login(request.id, f, s)).build())
            }
            // Both open the picker, which hands back one dataset (a dataset's authentication, not the response's: that one wants a whole response back).
            val open = if (locked) t("Unlock Plaintext") else t("Search Plaintext")
            r.addDataset(Dataset.Builder(row(this, open)).apply {
                f.ids.forEach { setValue(it, null) }
                chip(request, minOf(logins.size, room - 1), open, "")?.let { setInlinePresentation(it) }
            }.setAuthentication(picker(request.id, f)).build())
        }
        // Cards and identities: a row for each kind the screen has fields for, which opens Plaintext's list of them.
        val profiles = request.fillContexts.lastOrNull()?.let { Profiles.parse(this, it.structure) }
        var offered = false
        if (profiles != null && profiles.kinds.isNotEmpty()) {
            model.lockIfIdle()
            val locked = model.locked || model.outOfSight
            // Locked, only the kinds saved when it last looked (any, before it has); unlocked, it looks again.
            val saved = if (locked) model.vault.autofillKinds ?: setOf("card", "identity") else setOf("card", "identity").filter { model.core.autofillProfiles(it).isNotEmpty() }
            profiles.kinds.filter { it in saved }.forEachIndexed { k, kind ->
                val fields = profiles.of(kind).map { it.first }
                // Locked, a login's field (an email that's also an identity's) offers to unlock once.
                val ids = fields - (if (locked && fills) f!!.ids.toSet() else emptySet())
                if (ids.isEmpty()) return@forEachIndexed
                val text = if (locked) t("Unlock Plaintext") else if (kind == "card") t("Fill a card") else t("Fill an identity")
                // On a login's field too, after its chips (the keyboard cuts what it has no room for there).
                val chipAt = minOf(k + if (fills && ids.any { it in f!!.ids }) loginChips else 0, maxOf(room - 1, 0))
                r.addDataset(Dataset.Builder(row(this, text)).apply {
                    ids.forEach { setValue(it, null) }
                    chip(request, chipAt, text, "")?.let { setInlinePresentation(it) }
                }.setAuthentication(profilePicker(request.id, profiles, kind)).build())
                offered = true
            }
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
        callback.onSuccess(if (fills || p != null || offered) r.build() else null)
    }

    /** The person tapped Save in the system's prompt: the login opens in Plaintext's editor (after an unlock if locked). */
    override fun onSaveRequest(request: SaveRequest, callback: SaveCallback) {
        val (f, earlier) = saved(screens(request.fillContexts)) { recent(it) } ?: return callback.onFailure(t("Plaintext didn't find a password to save."))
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
                    ?: model.say(if (title.isEmpty()) t("This login has nothing to fill here.") else t("{title} has nothing to fill here.", "title" to title))
            }
        }
    }
}

/**
 * A card's or an identity's row tapped: unlocks if needed, then lists them, and fills the one the person picks. Always
 * on a screen of Plaintext's own, never at once: a card isn't saved for a site or an app, so one that fired the row
 * itself (the app being filled holds it) would otherwise get every card without a tap.
 */
class AutofillProfileActivity : UnlockingActivity() {
    @Suppress("DEPRECATION")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val (target, kind) = intent.data?.toString()?.let(::profilePinned) ?: return finish()
        // The screen's structure, from the app that launched this: it must be the page or app the row was pinned to.
        val p = runCatching { intent.getParcelableExtra<AssistStructure>(AutofillManager.EXTRA_ASSIST_STRUCTURE)?.let { Profiles.parse(this, it) } }.getOrNull()
        if (p == null || p.target != target || kind !in p.kinds) return finish()
        unlockThen { ProfilePicker(p, kind) }
    }
}

/**
 * A Plaintext screen another app's request opens (Autofill's picker, a passkey): secure, unlocks first, and counts as
 * Plaintext in sight for auto-lock, as the app's own screen does.
 */
open class UnlockingActivity : FragmentActivity() {
    override fun attachBaseContext(base: Context) = super.attachBaseContext(L10n.wrap(base))

    /** Shows [unlocked] once Plaintext is unlocked, after its lock screen when it's locked; [handoff]: see [Model.handOff]. */
    protected fun unlockThen(handoff: String? = null, unlocked: @Composable () -> Unit) {
        secureWindow()
        enableEdgeToEdge()
        // Not while an unlock or sign-in waits on its security key in the browser: this screen's lock would cancel it.
        if (model.external && model.keyPage != null) {
            Toast.makeText(this, t("Finish signing in to Plaintext first."), Toast.LENGTH_LONG).show()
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
                            Text(t("Open Plaintext and sign in first."), color = P.fg, modifier = m.padding(16.dp))
                        }
                        model.locked -> UnlockScreen(feedback = false) // not in the middle of a fill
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
        if (form.username == null && form.password == null && code == null) return@act model.say(if (s.title.isEmpty()) t("This login has no one-time code to fill.") else t("{title} has no one-time code to fill.", "title" to s.title))
        if (remember) {
            d.urls = d.urls + form.target
            model.call { it.putItem(s.accountId, s.vaultId, s.id, d) }
        }
        fill(s.title, d.username, d.password, code)
    }

    Screen(t("Fill into {name}", "name" to form.shown), onBack = activity::finish, close = true) { m ->
        Column(m.fillMaxSize().unobscured().imePadding(), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(Modifier.widthIn(max = 640.dp).fillMaxWidth()) {
                Field(t("Search all logins"), query, { query = it }, Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                LazyColumn(Modifier.fillMaxWidth(), rememberListState(saved, found)) {
                    if (saved.isEmpty() && query.isBlank()) item {
                        val name = "name" to form.shown
                        Text(if (form.username == null && form.password == null) t("No login with a one-time code is saved for {name} yet. Search to fill another login.", name) else t("Nothing is saved for {name} yet. Search to fill another login.", name), color = P.muted, modifier = Modifier.padding(16.dp))
                    }
                    // On an unverified page the app's own logins are still listed, but each asks first, naming the page.
                    items(saved, key = { it.ref.key }) { s -> ItemRow(s) { if (form.unverified) other = s else pickSaved(s) } }
                    if (found.isNotEmpty()) item {
                        Text(t("Other logins"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(16.dp, 12.dp, 16.dp, 4.dp))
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
            title = { Text(if (s.title.isEmpty()) t("Fill this login?") else t("Fill {title}?", "title" to s.title)) },
            text = { Text(if (form.unverified) t("This is a web page inside an app, {name}, and Plaintext can't check its address. Fill it only if this is where you use it.", "name" to form.shown) else t("It isn't saved for {name}. Fill it only if this is where you use it.", "name" to form.shown)) },
            confirmButton = {
                if (writable) TextButton(onClick = { other = null; pickOther(s, true) }, Modifier.unobscured()) { Text(t("Fill and remember")) }
                TextButton(onClick = { other = null; pickOther(s, false) }, Modifier.unobscured()) { Text(t("Fill once")) }
            },
            dismissButton = { TextButton(onClick = { other = null }) { Text(t("Cancel")) } },
        )
    }
}

@Suppress("DEPRECATION")
@Composable
private fun ProfilePicker(p: Profiles, kind: String) {
    val activity = LocalContext.current as Activity
    val model = activity.model
    val items = remember(model.version) { model.core.autofillProfiles(kind) }

    fun pick(s: ItemSummary) {
        val fields = p.of(kind)
        runCatching { model.core.fillProfile(s.accountId, s.vaultId, s.id, fields.map { it.second }) }.onFailure { model.show(it) }.onSuccess { fills ->
            val values = fields.zip(fills).mapNotNull { (f, v) ->
                when {
                    f.second.tag == "select" -> v.option.takeIf { it >= 0 }?.let { f.first to AutofillValue.forList(it) }
                    v.text.isNotEmpty() -> f.first to AutofillValue.forText(v.text)
                    else -> null
                }
            }
            if (values.isEmpty()) return model.say(t("{title} has nothing to fill here.", "title" to s.title.ifEmpty { s.subtitle }))
            activity.fillWith(Dataset.Builder(row(activity, s.title)).apply { values.forEach { (id, v) -> setValue(id, v) } }.build())
        }
    }

    Screen(t("Fill into {name}", "name" to p.shown), onBack = activity::finish, close = true) { m ->
        Column(m.fillMaxSize().unobscured(), horizontalAlignment = Alignment.CenterHorizontally) {
            LazyColumn(Modifier.widthIn(max = 640.dp).fillMaxWidth(), rememberListState(items)) {
                if (items.isEmpty()) item {
                    Text(if (kind == "card") t("No cards are saved in Plaintext yet.") else t("No identities are saved in Plaintext yet."), color = P.muted, modifier = Modifier.padding(16.dp))
                }
                items(items, key = { it.ref.key }) { s -> ItemRow(s) { pick(s) } }
            }
        }
    }
}
