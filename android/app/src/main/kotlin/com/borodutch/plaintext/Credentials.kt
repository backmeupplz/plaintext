package com.borodutch.plaintext

import android.app.Activity
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.CancellationSignal
import android.os.OutcomeReceiver
import android.os.SystemClock
import android.util.Base64
import androidx.activity.compose.BackHandler
import androidx.annotation.RequiresApi
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.GetCredentialResponse
import androidx.credentials.GetPasswordOption
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PasswordCredential
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.ClearCredentialException
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.CreateCredentialUnknownException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.GetCredentialUnknownException
import androidx.credentials.exceptions.domerrors.InvalidStateError
import androidx.credentials.exceptions.publickeycredential.CreatePublicKeyCredentialDomException
import androidx.credentials.provider.AuthenticationAction
import androidx.credentials.provider.BeginCreateCredentialRequest
import androidx.credentials.provider.BeginCreateCredentialResponse
import androidx.credentials.provider.BeginCreatePublicKeyCredentialRequest
import androidx.credentials.provider.BeginGetCredentialRequest
import androidx.credentials.provider.BeginGetCredentialResponse
import androidx.credentials.provider.BeginGetPasswordOption
import androidx.credentials.provider.BeginGetPublicKeyCredentialOption
import androidx.credentials.provider.CallingAppInfo
import androidx.credentials.provider.CreateEntry
import androidx.credentials.provider.CredentialEntry
import androidx.credentials.provider.CredentialProviderService
import androidx.credentials.provider.PasswordCredentialEntry
import androidx.credentials.provider.PendingIntentHandler
import androidx.credentials.provider.ProviderClearCredentialStateRequest
import androidx.credentials.provider.PublicKeyCredentialEntry
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLDecoder
import java.net.URLEncoder
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.plaintext_ffi.PasskeyPlace
import uniffi.plaintext_ffi.PasskeyRegistration
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.RelyingParty
import uniffi.plaintext_ffi.assetLinksAllow
import uniffi.plaintext_ffi.webauthnAssertionJson
import uniffi.plaintext_ffi.webauthnClientData
import uniffi.plaintext_ffi.webauthnPrfSalts
import uniffi.plaintext_ffi.webauthnRegistrationJson
import uniffi.plaintext_ffi.webauthnRelyingParty
import uniffi.plaintext_ffi.webauthnRequest

/**
 * Plaintext as a Credential Manager provider (Android 14 and later): passkeys, and the logins saved for the app
 * asking, in the system's sign-in sheet. Locked, it offers only "Unlock Plaintext" (the list comes after unlocking);
 * unlocked, names only (title and username), never a secret: each entry answers through [CredentialActivity], which
 * checks the lock and the caller again. A new passkey is offered whenever an account is signed in.
 */
@RequiresApi(34)
class PlaintextCredentials : CredentialProviderService() {
    override fun onBeginGetCredentialRequest(request: BeginGetCredentialRequest, cancellationSignal: CancellationSignal, callback: OutcomeReceiver<BeginGetCredentialResponse, GetCredentialException>) {
        model.lockIfIdle()
        if (model.known.isEmpty()) return callback.onResult(BeginGetCredentialResponse())
        if (model.locked || model.outOfSight) {
            return callback.onResult(BeginGetCredentialResponse(authenticationActions = listOf(AuthenticationAction(t("Unlock Plaintext"), entryIntent(this, "unlock")))))
        }
        // An app's caller check may fetch the site's asset links.
        thread { callback.onResult(runCatching { credentialEntries(this, request) }.getOrDefault(BeginGetCredentialResponse())) }
    }

    override fun onBeginCreateCredentialRequest(request: BeginCreateCredentialRequest, cancellationSignal: CancellationSignal, callback: OutcomeReceiver<BeginCreateCredentialResponse, CreateCredentialException>) {
        // Passwords are saved through Autofill.
        if (request !is BeginCreatePublicKeyCredentialRequest || model.known.isEmpty()) return callback.onResult(BeginCreateCredentialResponse())
        // Only to a caller that may name the site, before anyone unlocks for it.
        thread {
            val ok = runCatching { webauthnRequest(request.requestJson)?.takeIf { it.supported }?.let { r -> request.callingAppInfo?.relyingParty(r.rpId) } != null }.getOrDefault(false)
            callback.onResult(BeginCreateCredentialResponse(if (ok) listOf(CreateEntry.Builder("Plaintext", entryIntent(this, "create")).build()) else emptyList()))
        }
    }

    override fun onClearCredentialStateRequest(request: ProviderClearCredentialStateRequest, cancellationSignal: CancellationSignal, callback: OutcomeReceiver<Void?, ClearCredentialException>) {
        callback.onResult(null)
    }
}

/**
 * The [CredentialActivity] entry for [what] (`unlock`, `create`, or `passkey`/`login` with the item and credential it
 * answers with), pinned in the data. Mutable, so the system can add the request; the app asking never holds it.
 */
private fun entryIntent(context: Context, what: String, vararg pin: String): PendingIntent {
    val data = (listOf(what) + pin).joinToString("/") { URLEncoder.encode(it, "UTF-8") }
    return PendingIntent.getActivity(
        context, 0, Intent(context, CredentialActivity::class.java).setData(Uri.parse("plaintext-credential:$data")),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
    )
}

private fun b64url(b: ByteArray) = Base64.encodeToString(b, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)

private fun unb64url(s: String) = runCatching { Base64.decode(s, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP) }.getOrNull()

private fun sha256(b: ByteArray) = MessageDigest.getInstance("SHA-256").digest(b)

/** The origin a listed browser (see [Browsers]) vouches for; null for any other app. */
@RequiresApi(34)
private fun CallingAppInfo.page(): String? = if (isOriginPopulated()) runCatching { getOrigin(Browsers.allowlist) }.getOrNull() else null

/** Logins are matched against the page a listed browser vouches for, else the app itself (by package, as Autofill does). */
@RequiresApi(34)
private fun CallingAppInfo.loginTarget() = page()?.trimEnd('/') ?: "androidapp://$packageName"

/**
 * The relying party [rpId] for this caller, and the origin its clientDataJSON names: a listed browser's page must be
 * on that site (as the browser checks it itself); an app needs the site's Digital Asset Links to name it and its
 * signing key. Null when it may not use [rpId]. May fetch, so never on the main thread.
 */
@RequiresApi(34)
private fun CallingAppInfo.relyingParty(rpId: String, waitMs: Long = 2_000): RelyingParty? {
    page()?.let { return webauthnRelyingParty(rpId, it) }
    // ponytail: an app signed by several keys is refused; checking each of them is the upgrade if one asks.
    val signing = signingInfo
    if (signing.hasMultipleSigners()) return null
    val cert = sha256(signing.apkContentsSigners.singleOrNull()?.toByteArray() ?: return null)
    return if (AssetLinks.allow(rpId, packageName, cert, waitMs)) RelyingParty(rpId, "android:apk-key-hash:" + b64url(cert)) else null
}

/** A site's `/.well-known/assetlinks.json`, read for each app at most every 10 minutes (only answers that arrived are kept). */
@RequiresApi(34)
internal object AssetLinks {
    private const val KEEP_MS = 10 * 60_000L
    private val known = ConcurrentHashMap<String, Pair<Long, Boolean>>()

    private val fetches = Executors.newCachedThreadPool()
    private val deadlines = Executors.newSingleThreadScheduledExecutor()
    /** One fetch at a time for each site and app, however often it's asked about meanwhile. */
    private val running = ConcurrentHashMap<String, Future<Boolean>>()

    /**
     * Waits [waitMs] at most (the system gives a provider a few seconds to list what it has); a fetch that takes longer
     * goes on, and its answer counts next time.
     */
    fun allow(rp: String, pkg: String, cert: ByteArray, waitMs: Long): Boolean {
        // A domain name, not an IP address: the last label starts with a letter.
        if (!Regex("([a-z0-9-]+\\.)+[a-z][a-z0-9-]*").matches(rp)) return false
        val key = "$rp $pkg ${b64url(cert)}"
        known[key]?.takeIf { System.currentTimeMillis() - it.first < KEEP_MS }?.let { return it.second }
        val check = running.computeIfAbsent(key) {
            fetches.submit<Boolean> {
                try {
                    val file = fetch("https://$rp/.well-known/assetlinks.json") ?: return@submit false
                    assetLinksAllow(file, pkg, cert).also {
                        // ponytail: dropped wholesale past 256 sites and apps; an LRU is the upgrade if anyone gets near that.
                        if (known.size > 256) known.clear()
                        known[key] = System.currentTimeMillis() to it
                    }
                } finally {
                    // Waits for computeIfAbsent to have stored this one, so a later ask fetches afresh.
                    running.remove(key)
                }
            }
        }
        return runCatching { check.get(waitMs, TimeUnit.MILLISECONDS) }.getOrDefault(false)
    }

    /** No redirects (the file must be the site's own), 3 seconds to connect, 8 seconds in all, 256 KB at most. */
    private fun fetch(url: String): String? = (URL(url).openConnection() as HttpURLConnection).run {
        instanceFollowRedirects = false
        connectTimeout = 3_000
        readTimeout = 3_000
        // Closed from outside at the deadline: a server that trickles its handshake or headers can't hold the thread.
        val cut = deadlines.schedule({ disconnect() }, 8, TimeUnit.SECONDS)
        val deadline = SystemClock.elapsedRealtime() + 8_000
        try {
            if (responseCode != 200) return null
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(8192)
            inputStream.use {
                while (true) {
                    val n = it.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    if (out.size() > 256 * 1024 || SystemClock.elapsedRealtime() > deadline) return null
                }
            }
            out.toString(Charsets.UTF_8.name())
        } finally {
            cut.cancel(false)
            disconnect()
        }
    }
}

/** The sign-in sheet's entries for [request], unlocked: the caller's passkeys for the site it names, and its logins. */
@RequiresApi(34)
private fun credentialEntries(context: Context, request: BeginGetCredentialRequest, handoff: String = ""): BeginGetCredentialResponse {
    val info = request.callingAppInfo ?: return BeginGetCredentialResponse()
    val core = context.model.core
    val out = mutableListOf<CredentialEntry>()
    for (o in request.beginGetCredentialOptions) when (o) {
        is BeginGetPasswordOption -> core.loginsFor(info.loginTarget()).filter {
            it.hasPassword && it.hasUsername && it.kind == "login" && (o.allowedUserIds.isEmpty() || it.subtitle in o.allowedUserIds)
        }.forEach { s ->
            out += PasswordCredentialEntry.Builder(context, s.subtitle, entryIntent(context, "login", s.accountId, s.vaultId, s.id, handoff), o).setDisplayName(s.title).build()
        }
        is BeginGetPublicKeyCredentialOption -> {
            val r = webauthnRequest(o.requestJson) ?: continue
            val found = core.passkeysFor(r.rpId).filter { p -> r.credentials.isEmpty() || r.credentials.any { it.contentEquals(p.credentialId) } }
            // The caller check (maybe a fetch) only for a site Plaintext has passkeys for.
            if (found.isEmpty() || info.relyingParty(r.rpId) == null) continue
            found.forEach { p ->
                val pin = entryIntent(context, "passkey", p.accountId, p.vaultId, p.itemId, b64url(p.credentialId), handoff)
                out += PublicKeyCredentialEntry.Builder(context, p.userName.ifEmpty { p.title }.ifEmpty { p.rpId }, pin, o).setDisplayName(p.title).build()
            }
        }
    }
    return BeginGetCredentialResponse(out)
}

private const val ANSWERING = "answering"
private const val PROBLEM = "problem"

/**
 * An entry picked in the system's sheet: unlocks if needed (the list of [credentialEntries], a passkey, a login or a
 * new passkey), checks the caller again against the request the system hands over, and answers it.
 */
@RequiresApi(34)
class CredentialActivity : UnlockingActivity() {
    private var problem by mutableStateOf<String?>(null)
    private var answering = false
    /** Where a new passkey goes, being asked. */
    private var asking by mutableStateOf<PasskeyAsk?>(null)
    /** Plaintext had to be unlocked when this opened: the unlock opens from this device's copies, and syncs after. */
    private var wasLocked = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val pin = intent.data?.takeIf { it.scheme == "plaintext-credential" }?.encodedSchemeSpecificPart?.split('/')
            ?.map { runCatching { URLDecoder.decode(it, "UTF-8") }.getOrNull() ?: return finish() } ?: return finish()
        // Recreated while answering (a change the manifest doesn't keep it through): trying again could save a second passkey.
        if (savedInstanceState?.getBoolean(ANSWERING) == true) {
            answering = true
            fail(pin, savedInstanceState.getString(PROBLEM) ?: if (pin.first() == "create") t("Plaintext was interrupted, and the passkey may have been saved anyway. Try signing in with it before you make another.") else t("Plaintext was interrupted. Try again."))
        }
        // An entry from the list an unlock just handed back (see [Model.handOff]) carries its nonce last.
        val handoff = pin.takeIf { (it.first() == "passkey" && it.size == 6) || (it.first() == "login" && it.size == 5) }?.last()
        unlockThen(handoff) {
            val p = problem
            if (p != null) Screen("Plaintext", onBack = ::finish, close = true) { m ->
                Box(m.fillMaxSize(), contentAlignment = Alignment.TopCenter) { Text(p, color = P.fg, modifier = Modifier.widthIn(max = 640.dp).fillMaxWidth().padding(16.dp)) }
            }
            else asking?.takeIf { it.chosen == null }?.let { PasskeyPrompt(it, onBack = ::finish) } ?: run {
                // Leaving mid-save would keep a passkey the site never hears about.
                BackHandler(enabled = pin.first() == "create") {}
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
            }
            LaunchedEffect(Unit) { start(pin) }
        }
        // After unlockThen: out of sight it locked, unless the pick came from a list just handed back (still unlocked).
        wasLocked = model.locked
    }

    override fun onStart() {
        super.onStart()
        // Locked as it came back (idle too long): the unlock here opens from this device's copies too.
        if (model.locked) wasLocked = true
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        // While it still asks where a new passkey goes, nothing is under way: it asks again.
        outState.putBoolean(ANSWERING, answering && (problem != null || asking.let { it == null || it.chosen != null }))
        outState.putString(PROBLEM, problem)
    }

    /**
     * Answers once, in the activity's scope: a lock meanwhile shows the lock screen but doesn't cut off a passkey
     * being saved on the server, which the site must then hear about.
     */
    private fun start(pin: List<String>) {
        if (answering) return
        answering = true
        // The sheet's tap isn't one of Plaintext's: the idle lock counts from here.
        model.touch()
        lifecycleScope.launch {
            try {
                answer(pin)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                fail(pin, when (e) {
                    is PlaintextException.Network -> if (pin.first() == "create") t("Couldn't reach your server, so the passkey wasn't saved. Try again when you're online.") else t("Couldn't reach your server. Try again when you're online.")
                    is PlaintextException.SignedOut -> t("Open Plaintext and sign in again.")
                    else -> errorText(e)
                })
            }
        }
    }

    private fun fail(pin: List<String>, why: String) = when (pin.first()) {
        "create" -> refuseCreate(why)
        // The list the sheet waits for: it just isn't there.
        "unlock" -> { setResult(Activity.RESULT_CANCELED); problem = why }
        else -> refuse(why)
    }

    private suspend fun answer(pin: List<String>) {
        // Unlocked here, it opened from this device's copies: the list or the fill waits for the sync the unlock
        // started, so it has what the server has (an item from another device, a changed password) and no account
        // the server signed out. A new passkey needn't: the save pulls first.
        if (wasLocked && pin.first() != "create") snapshotFlow { model.syncing }.first { !it }
        when (pin.first()) {
            "unlock" -> {
                val r = PendingIntentHandler.retrieveBeginGetCredentialRequest(intent) ?: return finish()
                val nonce = java.util.UUID.randomUUID().toString()
                val entries = withContext(Dispatchers.IO) { credentialEntries(this@CredentialActivity, r, nonce) }
                // Locked while it waited or listed: no empty list for the sheet.
                if (model.locked) { fail(pin, t("Plaintext locked before it could list your sign-ins. Try again.")); return }
                // "Immediately": the entry picked next opens Plaintext again, and finds it still unlocked.
                // Only from this screen still showing: the person may have left it for the app while the list was made.
                if (entries.credentialEntries.isNotEmpty() && lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) model.handOff(nonce)
                reply { PendingIntentHandler.setBeginGetCredentialResponse(it, entries) }
            }
            "passkey" -> if (pin.size == 6) signIn(pin[1], pin[2], pin[3], unb64url(pin[4]) ?: return finish()) else finish()
            "login" -> if (pin.size == 5) login(ItemRef(pin[1], pin[2], pin[3])) else finish()
            "create" -> create()
            else -> finish()
        }
    }

    private fun reply(set: (Intent) -> Unit) {
        setResult(Activity.RESULT_OK, Intent().also(set))
        finish()
    }

    /** The request fails with [e]; the screen says why until closed. */
    private fun refuse(why: String, e: GetCredentialException = GetCredentialUnknownException(why)) {
        setResult(Activity.RESULT_OK, Intent().also { PendingIntentHandler.setGetCredentialException(it, e) })
        problem = why
    }

    private fun refuseCreate(why: String, e: CreateCredentialException = CreateCredentialUnknownException(why)) {
        setResult(Activity.RESULT_OK, Intent().also { PendingIntentHandler.setCreateCredentialException(it, e) })
        problem = why
    }

    private suspend fun signIn(account: String, vault: String, item: String, credential: ByteArray) {
        val request = PendingIntentHandler.retrieveProviderGetCredentialRequest(intent) ?: return finish()
        val o = request.credentialOptions.filterIsInstance<GetPublicKeyCredentialOption>().firstOrNull() ?: return finish()
        val r = webauthnRequest(o.requestJson) ?: return refuse(t("Plaintext can't read this sign-in request."))
        val rp = withContext(Dispatchers.IO) { request.callingAppInfo.relyingParty(r.rpId, 10_000) } ?: return refuse(t("This app can't use passkeys for {site}.", "site" to r.rpId.take(100)))
        val p = model.core.passkeysFor(r.rpId).firstOrNull { it.accountId == account && it.vaultId == vault && it.itemId == item && it.credentialId.contentEquals(credential) }
            ?.takeIf { p -> r.credentials.isEmpty() || r.credentials.any { it.contentEquals(p.credentialId) } }
            ?: return refuse(t("That passkey isn't in Plaintext any more."))
        // A listed browser hashes its own clientDataJSON; for an app, Plaintext makes it.
        val browserHash = o.clientDataHash?.takeIf { !rp.origin.startsWith("android:") }
        val clientData = if (browserHash == null) webauthnClientData("webauthn.get", r.challenge, rp.origin, null) else null
        val a = model.call { it.passkeyAssert(p.accountId, p.vaultId, p.itemId, p.rpId, p.credentialId, browserHash ?: sha256(clientData!!), webauthnPrfSalts(o.requestJson, p.credentialId)) }
        // Locked while it signed: nothing goes out (a new passkey still does: it's saved already).
        if (model.locked) return refuse(t("Plaintext locked before the sign-in finished. Try again."))
        val json = webauthnAssertionJson(p.credentialId, a, clientData)
        reply { PendingIntentHandler.setGetCredentialResponse(it, GetCredentialResponse(PublicKeyCredential(json))) }
    }

    private suspend fun login(ref: ItemRef) {
        val request = PendingIntentHandler.retrieveProviderGetCredentialRequest(intent) ?: return finish()
        if (request.credentialOptions.none { it is GetPasswordOption }) return finish()
        // Only while still saved for this app or page.
        val l = model.call { it.fillLogin(ref.account, ref.vault, ref.item, request.callingAppInfo.loginTarget()) }
        if (l.username.isEmpty() || l.password.isEmpty()) return refuse(t("That login has no username or password."))
        if (model.locked) return refuse(t("Plaintext locked before it could fill the login. Try again."))
        reply { PendingIntentHandler.setGetCredentialResponse(it, GetCredentialResponse(PasswordCredential(l.username, l.password))) }
    }

    private suspend fun create() {
        val request = PendingIntentHandler.retrieveProviderCreateCredentialRequest(intent) ?: return finish()
        val c = request.callingRequest as? CreatePublicKeyCredentialRequest ?: return finish()
        val r = webauthnRequest(c.requestJson)?.takeIf { it.supported } ?: return refuseCreate(t("Plaintext can't make the kind of passkey this site asks for."))
        val rp = withContext(Dispatchers.IO) { request.callingAppInfo.relyingParty(r.rpId, 10_000) } ?: return refuseCreate(t("This app can't make passkeys for {site}.", "site" to r.rpId.take(100)))
        if (model.core.passkeysFor(r.rpId).any { p -> r.credentials.any { it.contentEquals(p.credentialId) } }) {
            return refuseCreate(t("Plaintext already has a passkey for this account on {site}. Sign in with that one.", "site" to r.rpId.take(100)), CreatePublicKeyCredentialDomException(InvalidStateError()))
        }
        val browserHash = c.clientDataHash?.takeIf { !rp.origin.startsWith("android:") }
        val clientData = if (browserHash == null) webauthnClientData("webauthn.create", r.challenge, rp.origin, null) else null
        val ask = PasskeyAsk(r.rpId, r.userName) { model.core.passkeyPlaces(r.rpId, r.rpName, r.userName, r.userHandle, it) }
        asking = ask
        var reg: PasskeyRegistration? = null
        while (reg == null) {
            val place = snapshotFlow { ask.chosen }.filterNotNull().first()
            // It reaches the server before the site hears back, or nothing is saved.
            reg = try {
                model.call { it.passkeyRegister(place, r.rpId, r.rpName, r.userName, r.userHandle, webauthnPrfSalts(c.requestJson, byteArrayOf())) }
            } catch (e: PlaintextException.Invalid) {
                // The login or its vault changed since it was listed: it's asked again.
                ask.again(errorText(e))
                null
            }
        }
        val json = webauthnRegistrationJson(reg, clientData, c.requestJson) ?: return refuseCreate(t("Plaintext couldn't make a passkey."))
        reply { PendingIntentHandler.setCreateCredentialResponse(it, CreatePublicKeyCredentialResponse(json)) }
    }
}

/** A new passkey for [user] on [site], until the person says where it goes; [places] lists where it can, by a search. */
private class PasskeyAsk(val site: String, val user: String, val places: (String) -> List<PasskeyPlace>) {
    /** Where, once they pressed Save: it's being saved. */
    var chosen by mutableStateOf<PasskeyPlace?>(null)
    /** Why the last place wouldn't do. */
    var problem by mutableStateOf<String?>(null)
        private set

    fun again(why: String) { problem = why; chosen = null }
}

/** Where a new passkey goes (DESIGN "Where it's saved"): the site's logins and *New login*, one picked, or any login by a search. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PasskeyPrompt(ask: PasskeyAsk, onBack: () -> Unit) {
    val model = LocalContext.current.model
    var query by remember { mutableStateOf("") }
    // What the person picked, else what's picked for them, which a sync still running may change.
    var picked by remember { mutableStateOf<PasskeyPlace?>(null) }
    val first = remember(model.version) { ask.places("").firstOrNull { it.picked } }
    val found = remember(model.version, query) { ask.places(query) }
    fun same(a: PasskeyPlace, b: PasskeyPlace) = a.account == b.account && a.vault == b.vault && a.item == b.item
    val place = (picked ?: first)?.let { p -> found.firstOrNull { same(it, p) } ?: p }
    val site = "site" to ask.site.take(100)
    // With the keyboard up, a phone has room only for what the search found: a pick or Done brings the rest back.
    val typing = WindowInsets.isImeVisible
    val focus = LocalFocusManager.current
    StepPage(
        if (typing) "" else if (ask.user.isEmpty()) t("Save a passkey for {site}?", site) else t("Save a passkey for {user} on {site}?", "user" to ask.user.take(60), site),
        onBack = onBack,
        actions = {
            // Beside the button, so it's seen before it's pressed.
            if (!typing && place != null && place.others.isNotEmpty()) Note(t("Everyone in {vault} will be able to use this passkey too: {names}.", "vault" to vaultName(place.vaultName), "names" to place.others.joinToString()))
            if (!typing) PrimaryButton(t("Save passkey"), { ask.chosen = place }, enabled = place != null)
        },
    ) {
        ask.problem?.let { Note(it, P.danger) }
        if (!typing) Text(t("Where to save it"), color = P.muted, style = MaterialTheme.typography.labelLarge)
        Field(t("Search logins"), query, { query = it })
        Group {
            // Picked, then searched past: it stays in sight, since Save passkey goes there.
            (if (typing || place == null || place in found) found else listOf(place) + found).forEach { p ->
                Choice(p == place, { picked = p; focus.clearFocus() }) {
                    Text(if (p.item.isEmpty()) t("New login") else p.title.ifEmpty { t("Untitled") }, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content))
                    val account = if (model.accounts.size > 1) model.account(p.account)?.let { accountLabel(it.server, it.username) }.orEmpty() else ""
                    Text(listOf(p.username, vaultName(p.vaultName), account).filter { it.isNotEmpty() }.joinToString(" · "), color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
                    if (p.others.isNotEmpty()) Text(t("Shared with {names}", "names" to p.others.joinToString()), color = P.warn, style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}
