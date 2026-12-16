package com.borodutch.plaintext

import android.content.Context
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import android.security.keystore.KeyPermanentlyInvalidatedException
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.plaintext_ffi.AccountInfo
import uniffi.plaintext_ffi.InboxEntry
import uniffi.plaintext_ffi.ItemData
import uniffi.plaintext_ffi.ItemSummary
import uniffi.plaintext_ffi.LeaveCheck
import uniffi.plaintext_ffi.LoginResult
import uniffi.plaintext_ffi.NoticeInfo
import uniffi.plaintext_ffi.PlaintextApp
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.UnlockData
import uniffi.plaintext_ffi.UnsentChanges
import uniffi.plaintext_ffi.VaultInfo
import uniffi.plaintext_ffi.WatchItem
import uniffi.plaintext_ffi.breachCount
import uniffi.plaintext_ffi.feedback
import uniffi.plaintext_ffi.itemTemplate
import uniffi.plaintext_ffi.newItemId
import uniffi.plaintext_ffi.sessionId
import uniffi.plaintext_ffi.totpCode
import java.io.File
import java.security.UnrecoverableKeyException

/** An error worded for people, raised by the app itself. */
class UserError(message: String) : Exception(message)

/** The sentence to show: written in Rust, so every app says the same. */
fun errorText(e: Throwable): String = when (e) {
    is PlaintextException, is UserError -> e.message ?: ""
    else -> "Something went wrong. Try again."
}

/** Points at one item of one account. */
data class ItemRef(val account: String, val vault: String, val item: String) {
    val key get() = "$account/$vault/$item"
}

val ItemSummary.ref get() = ItemRef(accountId, vaultId, id)
val VaultInfo.key get() = "$accountId/$id"

/** What the home list shows. */
sealed interface Filter {
    data object All : Filter
    data object Favorites : Filter
    data object Archive : Filter
    data object Trash : Filter
    data class Vault(val account: String, val id: String) : Filter
}

enum class Tab { Items, Watchtower, Inbox, Settings }

/** Screens pushed over the tabs. */
sealed interface Route {
    data class Item(val ref: ItemRef) : Route
    data class Edit(val account: String, val vault: String, val item: String?, val data: ItemData) : Route {
        /** The half-filled form and a new item's id, kept here rather than in the editor so a rotation or a fold that
         *  moves the editor between a dialog and the screen keeps them. In memory only, never in saved state. */
        var draft by mutableStateOf(data)
        val newId: String by lazy { newItemId() }
        /** A save on its way, and the last one's error. */
        var busy by mutableStateOf(false)
        var error by mutableStateOf<String?>(null)
    }
    data object Vaults : Route
    data class Vault(val account: String, val id: String) : Route
    data class Activity(val account: String, val vault: String) : Route
    data class Verify(val account: String, val username: String) : Route
    data object Agents : Route
    data object Import : Route
    data object Export : Route
    data class AddDevice(val account: String) : Route
    data class Account(val account: String) : Route
    data object Security : Route
    data object AddAccount : Route
    data class People(val account: String) : Route
    data class Team(val account: String) : Route
}

/** The vault the banner's problem ([text]) names: to leave, or whose unsent changes it offers to drop. */
data class Unsent(val text: String, val account: String, val vault: String)

/** A vault to leave, once the person confirms. */
data class LeaveRequest(val account: String, val vault: String, val check: LeaveCheck)

/** Changes to drop, once the person confirms; [warning] is the vault's sync warning when they were asked for. */
data class UnsentRequest(val account: String, val vault: String, val changes: UnsentChanges, val warning: String)

/** `long`: a sentence to read and act on (Send feedback's), shown as long as an undo. */
data class Toast(val text: String, val undo: (() -> Unit)? = null, val long: Boolean = false, val id: Long = System.nanoTime())

/**
 * The app's state, one per process (Activity recreation keeps it). Rust holds the keys and the vaults; this
 * keeps the lists Compose draws, re-read after every change.
 */
class Model(val context: Context) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val vault = Vault(context)
    val core = PlaintextApp(File(context.noBackupFilesDir, "plaintext").apply { mkdirs() }.path, deviceName(context))
    /** Google Play's billing, in an app Google Play installed (anywhere else the app links out to pay). */
    val play: Play? by lazy { if (linksOut(context)) null else Play(this) }

    // Left over if the process died while unlocked.
    init { File(context.cacheDir, "open").deleteRecursively() }

    var known by mutableStateOf(vault.known)
        private set
    /**
     * Accounts added while none of the others on this phone was open (the lock screen's sign-in, whose screen lock PIN
     * shows no password): they don't join biometric unlock, and nobody changes the app's settings or signs the others
     * out, until one of the others is open alongside them ([confirmOpen]).
     */
    var unconfirmed by mutableStateOf(vault.unconfirmed)
        private set
    /**
     * Not while only [unconfirmed] accounts are open, for one of the others that opens with a fingerprint: its owner can
     * open it that way, then sign it out. One that can't is the owner's way out when it can never open again (anyone
     * with the screen lock PIN could clear Plaintext's storage anyway).
     */
    fun maySignOut(id: String) = !restricted || id in unconfirmed || !vault.hasSession(id) || !sessionsStored

    /** Only [unconfirmed] accounts are open (or none: locked) while others are on this phone. */
    val restricted get() = isRestricted(known.map { it.id }, accounts.map { it.id }, unconfirmed)

    private fun storeUnconfirmed(v: Set<String>) {
        unconfirmed = v
        vault.unconfirmed = v
    }
    var accounts by mutableStateOf(listOf<AccountInfo>())
    var locked by mutableStateOf(true)
    var unlocking by mutableStateOf(false)
    /** A sign-in waiting for the account's security key (DESIGN "Signing in with a security key"): the server's approval page, which [KeyStep] opens. */
    var keyPage by mutableStateOf<String?>(null)
    private var afterKey: ((LoginResult) -> Unit)? = null

    var vaults by mutableStateOf(listOf<VaultInfo>())
    var items by mutableStateOf(listOf<ItemSummary>())
    var watch by mutableStateOf(listOf<WatchItem>())
    var inbox by mutableStateOf(mapOf<String, List<InboxEntry>>())
    /** Passwords found in breaches, by item key, once the check ran. */
    var breached by mutableStateOf(mapOf<String, ULong>())

    var filter: Filter by mutableStateOf(Filter.All)
    var query by mutableStateOf("")
    var tab by mutableStateOf(Tab.Items)
    val stack = mutableStateListOf<Route>()

    var toast by mutableStateOf<Toast?>(null)
    var banner by mutableStateOf<String?>(null)
    /** Server notices dismissed in this run ([dismissNotice]), as "account/notice": one the server didn't hear about
     *  (offline, say) doesn't keep coming back until the next launch. */
    private var dismissedNotices by mutableStateOf(setOf<String>())
    /** The first account's server notice (a change to its terms, say) the person hasn't dismissed. */
    val notice: Pair<AccountInfo, NoticeInfo>?
        get() = accounts.firstNotNullOfOrNull { a -> a.notice?.takeIf { "${a.id}/${it.id}" !in dismissedNotices }?.let { a to it } }

    /** The person has read the server's notice: no device shows it again. */
    fun dismissNotice(account: String, id: String) {
        dismissedNotices = dismissedNotices + "$account/$id"
        act { call { it.dismissNotice(account, id) } }
    }
    var bannerUnsent by mutableStateOf<Unsent?>(null)
    var bannerLeave by mutableStateOf<Unsent?>(null)
    /** The last [warn]ing: while the banner still shows it, it isn't replaced. */
    private var warned: String? = null
    /** How many sync problems the banner has shown ([showProblems]). */
    private var problemTurn = 0
    var reviewing by mutableStateOf<UnsentRequest?>(null)
    var leaving by mutableStateOf<LeaveRequest?>(null)
    var syncing by mutableStateOf(false)
    /** Bumped on every reload, so screens reading Rust directly (item detail) re-read too. */
    var version by mutableStateOf(0)
        private set
    /** An item in Recently Deleted to delete for good, once the person confirms. */
    var purging by mutableStateOf<ItemSummary?>(null)

    /** First run, between signup (or sign-in) and the end of onboarding: [known] is no longer empty. */
    var onboarding by mutableStateOf(false)
    /** An account added while unlocked whose onboarding hasn't finished: what [abandonSetup] stores if it never does. */
    private var pending: Pair<String, UnlockData?>? = null
    /** Bumped by every lock that does something; an unlock or signup that sees it change gives up. */
    var epoch = 0
        private set
    /** The lock screen's owner check passed and no lock has happened since: adding an account from there may open the app. */
    var ownerChecked by mutableStateOf(false)
        private set
    /** Unlocks in flight: a lock must still go through while one runs. */
    private var opening = 0
    /** Signups and sign-ins in flight: a lock meanwhile bumps [epoch], so [addAccount] closes what they open. */
    private var adding = 0
    /** Those of them the lock screen began: the core may hold the account before [addAccount] knows its id, so [confirmOpen] waits. */
    private var marking = 0
    /** A lock came while a first-run signup was in flight: [addAccount] finishes it, and no other add starts meanwhile. */
    private var lockWaiting = false
    private var lastTouch = System.currentTimeMillis()
    private var idleJob: Job? = null

    /**
     * The biometric key's work, one call at a time and off the main thread: making the key can take many seconds in
     * StrongBox, and two saves at once could each make one.
     */
    private val keystore = Dispatchers.IO.limitedParallelism(1)

    // Before anything reads them (one Keystore call at a time).
    init { scope.launch { withContext(keystore) { vault.upgradeSessions() } } }

    /** Run a blocking Rust call off the main thread. */
    suspend fun <T> call(work: (PlaintextApp) -> T): T = withContext(Dispatchers.IO) { work(core) }

    /** Run a Rust call and show its error, if any. */
    fun act(work: suspend () -> Unit) {
        scope.launch { try { work() } catch (e: Exception) { show(e) } }
    }

    /** Work a tap started, by what it works on: the bar at the top shows progress until it ends. */
    val running = mutableStateListOf<String>()

    /** Run [work] as [key]; the same key again is ignored until it ends, so a second tap can't do it twice. */
    fun track(key: String, work: suspend () -> Unit) {
        if (key in running) return
        running += key
        scope.launch { try { work() } finally { running.remove(key) } }
    }

    /** [act] for a tap's work: shows progress, and ignores the same [key] again while it runs. */
    fun act(key: String, work: suspend () -> Unit) = track(key) { try { work() } catch (e: Exception) { show(e) } }

    /** [e] on the banner, with [then] after it (what to do next); nothing when it says nothing. */
    fun show(e: Throwable, then: String? = null) {
        // A screen left mid-load cancels its work: nothing went wrong.
        if (e is CancellationException) return
        if (e is PlaintextException.SignedOut) reload()
        // Work a lock cut short: the lock screen says nothing about it.
        if (e is PlaintextException.Locked && locked) return
        banner = afterWarning(listOfNotNull(errorText(e).ifEmpty { null }, then).joinToString(" "))
    }

    /** A [warn]ing is on the banner, maybe with an error after it. */
    private val warningUp get() = warned.let { it != null && banner?.startsWith(it) == true }

    /** [text] after the warning still up, if any, so it isn't lost. */
    private fun afterWarning(text: String) = warned?.takeIf { warningUp }?.let { if (text in it) it else "$it $text" } ?: text

    /** An error or note for the banner, after a warning still up. */
    fun say(text: String) { banner = afterWarning(text) }

    /** The banner's close button: sync problems a warning held back show now. */
    fun dismissBanner() {
        val held = warningUp
        banner = null
        if (held) showProblems()
    }

    /** A warning the person must see: another warning or an error joins it, and sync problems wait until it's dismissed. */
    fun warn(text: String) {
        banner = afterWarning(text)
        warned = banner
    }

    fun flash(text: String, long: Boolean = false, undo: (() -> Unit)? = null) {
        toast = Toast(text, undo, long)
    }

    /** *Send feedback…* (UI.md "Feedback"): the mail app with the email filled in. With none, the address and details
     *  go on the clipboard instead (a plain copy: nothing in them is secret), and a toast says so. */
    fun sendFeedback() {
        val mail = feedback(
            "Android", BuildConfig.VERSION_NAME, BuildConfig.VERSION_CODE.toString(), "Android ${Build.VERSION.RELEASE}",
            // The model, never the name the person gave the device.
            "${Build.MANUFACTURER} ${Build.MODEL}", java.util.Locale.getDefault().toLanguageTag(), known.map { it.server },
        )
        val send = android.content.Intent(android.content.Intent.ACTION_SENDTO, android.net.Uri.parse(mail.url))
            .putExtra(android.content.Intent.EXTRA_SUBJECT, mail.subject)
            .putExtra(android.content.Intent.EXTRA_TEXT, mail.body)
            .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            context.startActivity(send)
        } catch (_: android.content.ActivityNotFoundException) {
            Clipboard.copy(context, mail.text, sensitive = false, seconds = 0, scope = scope)
            flash("No mail app opened, so the address and details are copied: paste them into an email.", long = true)
        }
    }

    fun copy(text: String, what: String, sensitive: Boolean = true) {
        Clipboard.copy(context, text, sensitive, vault.clipboardSeconds, scope)
        flash("$what copied")
    }

    fun push(r: Route) = stack.add(r)
    /** A screen opened from the list or Settings: on a wide screen they stay beside it, so it replaces what the
     *  other pane shows rather than piling up (on a phone the stack is empty whenever the list shows). */
    fun open(r: Route) { stack.clear(); stack.add(r) }
    fun select(t: Tab) { tab = t; stack.clear() }
    fun pop() { if (stack.isNotEmpty()) stack.removeAt(stack.lastIndex) }

    // ----- Accounts -----

    fun known(id: String) = known.firstOrNull { it.id == id }
    fun account(id: String) = accounts.firstOrNull { it.id == id }
    val lockedAccounts get() = known.filter { k -> accounts.none { it.id == k.id } }

    private fun storeKnown(v: List<KnownAccount>) {
        known = v
        vault.known = v
    }

    /**
     * The Secret Key of an account already on this phone (the id comes from it alone) signs in to another server or
     * under another name: only from an unlocked account's Settings, since the next fingerprint unlock would hand its
     * stored session to that server, and the core keeps both accounts' copies in one place.
     */
    fun refuseReplacing(id: String, server: String, username: String? = null, mark: Boolean = restricted) {
        val k = known(id) ?: return
        // Before signing in only the server is known for sure: the username typed there isn't checked by the sign-in.
        if (!mark || (k.server == server && (username == null || k.username == username))) return
        throw UserError("That Secret Key belongs to ${k.name}, which is already on this phone. Unlock Plaintext first, then add it again from Settings.")
    }

    /** Right after signup or sign-in, before the Emergency Kit is on screen: keep the account and its Secret Key (the app may be killed there). */
    suspend fun remember(info: AccountInfo, secretKey: String, unlock: UnlockData?, mark: Boolean = restricted) {
        val k = KnownAccount(info.id, info.server, info.username)
        // What [refuseReplacing] checks before signing in, for a sign-in that didn't (or whose key arrived meanwhile):
        // close what the core just opened under that id on that server, even after a lock that had nothing to close.
        if (mark && known(k.id).let { it != null && it != k }) {
            core.forget(k.id)
            if (!locked) reload()
            refuseReplacing(k.id, k.server, k.username, mark)
        }
        // First run: the new account is open from here, so the idle lock watches too.
        if (known.isEmpty()) { onboarding = true; touch(); watchIdle() }
        pending = info.id to unlock
        if (mark && known(k.id) == null) storeUnconfirmed(unconfirmed + k.id)
        // Same name on the same server: an old account of a reset server is gone. Not from the lock screen, where its
        // server could otherwise sign one of the others out.
        val replaced = if (mark) emptyList() else known.filter { it.id != k.id && it.name == k.name }
        replaced.forEach { vault.forget(it.id) }
        storeKnown(known.filter { it.id != k.id && it !in replaced } + k)
        // Signup must still reach the Kit, which shows the key: the account exists on the server now.
        // Off the main thread: the first one makes this phone's key, in StrongBox when it has one.
        runCatching { withContext(Dispatchers.IO) { vault.saveSecretKey(info.id, secretKey) } }.onFailure {
            warn("This phone couldn't store the Secret Key of ${k.name}, so it's kept only until Plaintext stops running. Save its Emergency Kit now: you'll need it to sign in here again.")
        }
        // Only recorded now (ending the old ones waits for saveSession): if the app is killed on the Kit step,
        // the next new session ends this one.
        unlock?.let { recordSession(info.id, sessionId(it.token)) }
    }

    /**
     * Signup or sign-in that finishes even if the screen that started it goes away, so the Secret Key of an account
     * that now exists is never lost. A lock meanwhile leaves the account stored but closed.
     */
    suspend fun <T> addAccount(work: (PlaintextApp) -> T, parts: (T) -> Triple<AccountInfo, String, UnlockData?>): T {
        if (!mayAdd()) throw UserError("Plaintext locked. Unlock it first, then add the account.")
        val e = epoch
        // As it is when the add starts: an unlock while the server answers doesn't vouch for what the lock screen began.
        val mark = restricted
        return scope.async {
            adding++
            if (mark) marking++
            try {
                val r = try {
                    call(work)
                } catch (x: PlaintextException.KeyNeeded) {
                    // Locked meanwhile: a security-key step the sign-in asks for mustn't start behind the lock either.
                    // Nor one the lock screen began after the owner unlocked meanwhile.
                    if (epoch != e && (locked || mark)) { cancelKeyStep(); throw UserError("Plaintext locked meanwhile. Sign in again.") }
                    throw x
                } finally { if (--adding == 0) lockWaiting = false }
                val (info, sk, u) = parts(r)
                remember(info, sk, u, mark)
                if (epoch != e) {
                    abandonSetup()
                    // A first run's signup: [remember] started onboarding again, but the lock screen shows, not the kit.
                    // Begun on the lock screen while the owner's unlock is still opening the others: close only this one.
                    if (locked) { if (mark && opening > 0 && info.id in unconfirmed) core.forget(info.id) else core.lock(!sessionsStored); onboarding = false }
                    else {
                        // Begun on the lock screen and the owner unlocked meanwhile: what it opened mustn't stay open beside
                        // the owner's accounts, where the next unlock would confirm it. One already confirmed stays.
                        if (mark && info.id in unconfirmed) core.forget(info.id)
                        reload()
                    }
                }
                r
            } finally { if (mark) marking-- }
        }.await()
    }

    /** First run, unlocked, or the owner's check on the lock screen with no lock since. */
    fun mayAdd() = !lockWaiting && (known.isEmpty() || onboarding || !locked || ownerChecked)

    /**
     * The lock screen's "Sign in with your Emergency Kit" passed a biometric prompt. False while an unlock is opening the
     * accounts: it began before this check and won't end it, so a sign-in now would open beside the owner's accounts.
     */
    fun ownerConfirmed(): Boolean {
        if (opening > 0 || unlocking) return false
        ownerChecked = true; touch(); watchIdle()
        return true
    }
    /** The lock screen's sign-in closed: an account it added but didn't finish is kept, closed, as a lock would. */
    fun endOwnerCheck() { if (locked && ownerChecked) lock() }

    /**
     * Onboarding is done: store what unlocks the account and open it. Without [unlock] (signup made the account, but
     * signing in right after failed) it stays locked and opens with its password, like any locked account. False when
     * a lock while storing it already closed the screen that added it.
     */
    suspend fun added(info: AccountInfo, unlock: UnlockData?, secretKey: String): Boolean {
        val e = epoch
        remember(info, secretKey, unlock)
        // abandonSetup (a lock, or the screen going away) ran while the Secret Key was stored and already stores the
        // session: storing it again would seal the account key that store wipes, so it could never open.
        val mine = pending != null
        // Locked since the owner's check (or since unlocking): keep the account, but it doesn't open the app.
        if (!mayAdd()) { abandonSetup(); return false }
        pending = null
        if (unlock != null && mine) {
            opening++ // a lock while the session is stored must still go through
            try { saveSession(info.id, unlock).join() } finally { opening-- }
        }
        // Locked meanwhile: the account is kept, closed, and opens from the lock screen.
        if (epoch != e) { onboarding = false; return false }
        ownerChecked = false
        onboarding = false
        if (unlock != null) unlocked()
        return true
    }

    /** An added account's onboarding ended early (a lock, say, on the kit step): keep its session as onboarding would have. */
    fun abandonSetup() {
        val (id, u) = pending ?: return
        pending = null
        u?.let { saveSession(id, it) }
        known(id)?.let {
            // Its Secret Key only in memory: the kit is the only copy left once the app is closed.
            warn(
                if (vault.secretKeyUnstored(id)) "${it.name} was added. Save its Emergency Kit from Settings → ${it.username} now."
                else "${it.name} was added. Save its Emergency Kit from Settings → ${it.username}."
            )
        }
    }

    /** Nothing on this device can resume a session without the password. */
    private val sessionsStored get() = vault.biometrics && Vault.biometricsAvailable(context)

    /** Store [u] for biometric unlock (or forget the stored one, with it off), in the background; join to wait for it. */
    private fun saveSession(id: String, u: UnlockData): Job {
        // First: a Keystore error storing it mustn't leave the new session unrecorded.
        endReplaced(id, sessionId(u.token))
        return scope.launch { storeSession(id, u) }
    }

    private suspend fun storeSession(id: String, u: UnlockData) {
        try {
            // The setting as it is now, not when this was queued: turning it off meanwhile wins.
            withContext(keystore) {
                // Nor for an account signed out meanwhile.
                // Nor for one added from the lock screen and not confirmed since.
                if (!sessionsStored || vault.known.none { it.id == id } || id in vault.unconfirmed) return@withContext vault.forgetSession(id)
                vault.saveSession(id, u)
                Log.i("Plaintext", "Stored a session for biometric unlock")
            }
        } catch (e: Exception) {
            // A Keystore failure mustn't crash signup or block a password unlock: say so, and the password still works.
            Log.w("Plaintext", "Couldn't store the session for biometric unlock", e)
            runCatching { vault.forgetSession(id) }
            warn("This phone couldn't set up unlocking with your ${Vault.biometricName(context)}, so use your password for now. Try turning it off and on again in Settings → Security.")
        } finally {
            u.accountKey.fill(0)
        }
    }

    /**
     * This phone's sessions of each account are kept by id ([Vault.sessionIds]). A new one ends those it replaces,
     * which nothing could log out: a password unlock overwrote the session biometrics kept, or the app was killed
     * while one was open. Ids it couldn't end yet (offline, locked meanwhile) are tried again with the next new one.
     */
    private fun endReplaced(account: String, new: String) {
        val old = recordSession(account, new)
        if (old.isEmpty()) return
        scope.launch {
            val left = old.filter { sid -> runCatching { call { it.endOwnSession(account, sid) } }.isFailure }
            // Not after a sign-out meanwhile, nor over a newer session's list.
            if (known(account) == null || vault.sessionIds(account).lastOrNull() != new) return@launch
            vault.saveSessionIds(account, left + new)
        }
    }

    /** Keeps [new] as the account's newest session; returns the earlier ones. */
    private fun recordSession(account: String, new: String): List<String> {
        // ponytail: the 20 newest; older ones lapse with the server's 30-day session expiry.
        val old = vault.sessionIds(account).filter { it != new }.takeLast(20)
        vault.saveSessionIds(account, old + new)
        return old
    }

    /** Re-store every open account's session after the biometrics setting changes; Settings shows it as [BIOMETRICS] work. */
    fun biometricsChanged(on: Boolean) = act(BIOMETRICS) {
        if (restricted) return@act
        vault.biometrics = on
        if (!on) return@act withContext(keystore) { vault.forgetAllSessions() }
        for (id in accounts.map { it.id }) runCatching { call { it.unlockData(id) } }.onSuccess { saveSession(id, it).join() }
    }

    /** After a successful biometric prompt: open every account with a stored session. */
    fun unlockWithStoredSessions() {
        if (!locked || unlocking) return
        // Not with an unfinished lock-screen sign-in: the owner's unlock would vouch for the account it opened.
        endOwnerCheck()
        unlocking = true
        val e = epoch
        opening++ // from the start: a lock while the Keystore decrypts must still go through
        scope.launch {
            try {
                // Each account's newest recorded session, as of the tokens read below: see the resume.
                val newest = known.associate { it.id to vault.sessionIds(it.id).lastOrNull() }
                val started = android.os.SystemClock.elapsedRealtime()
                val sessions = try {
                    withContext(keystore) { vault.sessions() }
                } catch (x: Exception) {
                    Log.w("Plaintext", "Couldn't open the stored sessions", x)
                    if (x is KeyPermanentlyInvalidatedException || x is UnrecoverableKeyException) {
                        // A new fingerprint or face was enrolled (or the key is gone): the password is needed once.
                        withContext(keystore) { vault.forgetAllSessions() }
                        say("Your fingerprints or face changed, so enter your password once to turn biometric unlock back on.")
                    } else if (x is BioKeyException && withContext(keystore) { vault.bioKeyFailed() }) {
                        say("Unlocking with your ${Vault.biometricName(context)} had to be set up again. Enter your password once to turn it back on.")
                    } else {
                        say("Couldn't open your vaults with your ${Vault.biometricName(context)}. Try again, or use your password.")
                    }
                    unlocking = false
                    return@launch
                }
                // Stored sessions, but none opened: their key is gone, so they never will.
                if (sessions.isEmpty()) {
                    withContext(keystore) { vault.forgetAllSessions() }
                    say("Unlocking with your ${Vault.biometricName(context)} had to be set up again. Enter your password once to turn it back on.")
                    unlocking = false
                    return@launch
                }
                val opened = android.os.SystemClock.elapsedRealtime()
                Log.i("Plaintext", "Biometric unlock: the Keystore opened ${sessions.size} stored sessions in ${opened - started} ms")
                val errors = mutableListOf<String>()
                for (k in known) {
                    if (epoch != e) break
                    val u = sessions[k.id] ?: continue
                    if (account(k.id) != null) continue
                    try {
                        // From this device's copies: the sync after the unlock checks the session with the server.
                        call { it.resumeLocal(k.server, u) }
                    } catch (x: PlaintextException.SignedOut) {
                        vault.forgetSession(k.id)
                        errors += "${k.name} was signed out. Enter its password to sign in again."
                    } catch (x: Exception) {
                        errors += errorText(x)
                    }
                    // Open (a rollback or changed key opens it with an error too): a session stored before ids were
                    // recorded, or one a killed sign-in replaced, is the current one. Not if a password unlock saved
                    // a newer one meanwhile.
                    if (core.accounts().any { it.id == k.id } && vault.sessionIds(k.id).lastOrNull() == newest[k.id]) {
                        endReplaced(k.id, sessionId(u.token))
                    }
                }
                sessions.values.forEach { it.accountKey.fill(0) }
                Log.i("Plaintext", "Biometric unlock: the vaults opened in ${android.os.SystemClock.elapsedRealtime() - opened} ms")
                unlocking = false
                // Locked again while opening (the screen went off), and still locked: stay that way.
                if (epoch != e && locked) return@launch core.lock(!sessionsStored)
                reload()
                if (accounts.isNotEmpty()) unlocked()
                // A warning still up (an account added before the lock, say) stays, with the first error after it.
                banner = errors.firstOrNull()?.let(::afterWarning) ?: banner?.takeIf { warningUp }
            } finally {
                opening--
            }
        }
    }

    /** Unlock one account with its password; the Secret Key is kept on this device. */
    suspend fun unlock(k: KnownAccount, password: String) {
        val sk = withContext(Dispatchers.IO) {
            // Kept only in memory since storing it failed (a lock on the kit step, say): try again.
            vault.secretKey(k.id)?.also { if (vault.secretKeyUnstored(k.id)) runCatching { vault.saveSecretKey(k.id, it) } }
        } ?: throw UserError("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.")
        // As in [unlockWithStoredSessions]: an unfinished lock-screen sign-in closes first.
        endOwnerCheck()
        val e = epoch
        opening++
        val r = try {
            call { it.login(k.server, sk, password) }
        } catch (x: PlaintextException.KeyNeeded) {
            keyPage = core.pendingKeyPage()
            afterKey = { unlocked(k, it, e) }
            throw x
        } finally {
            opening--
        }
        unlocked(k, r, e)
    }

    private fun unlocked(k: KnownAccount, r: LoginResult, e: Int) {
        saveSession(k.id, r.unlock)
        // Locked again while signing in, and still locked: stay that way.
        if (epoch != e && locked) return core.lock(!sessionsStored)
        // A lock-screen add closed everything meanwhile: nothing to open the app to, as for the biometric unlock.
        if (locked && core.accounts().isEmpty()) return
        unlocked()
    }

    /** Finish an unlock that needed the security key: with its answer, once the approval page has one, or with a recovery code. */
    suspend fun finishUnlock(how: (PlaintextApp) -> LoginResult) {
        val e = epoch
        // This sign-in's own follow-up, taken before the server answers: another account's unlock waiting for its key by
        // then is left alone.
        val after = afterKey
        // Counted as opening, so a lock meanwhile goes through (and moves the epoch).
        opening++
        val r = try { call(how) } finally { opening-- }
        // Locked meanwhile: what just opened in Rust closes again.
        if ((epoch != e && locked) || after == null) { if (locked) core.lock(!sessionsStored); return }
        if (afterKey === after) { keyPage = null; afterKey = null }
        after(r)
    }

    fun cancelKeyStep() {
        core.cancelLogin()
        keyPage = null
        afterKey = null
    }

    private fun unlocked() {
        locked = false
        touch()
        reload()
        confirmOpen()
        watchIdle()
        syncAll()
    }

    /** [unconfirmed] accounts open alongside one of the others are the owner's: from now on they're like any other. */
    private fun confirmOpen() {
        val now = toConfirm(accounts.map { it.id }, unconfirmed, pending?.first)
        if (now.isEmpty() || restricted || marking > 0) return
        storeUnconfirmed(unconfirmed - now.toSet())
        scope.launch { for (id in now) runCatching { call { it.unlockData(id) } }.onSuccess { saveSession(id, it) } }
    }

    /** Auto-lock after the idle time, while unlocked, in the lock screen's sign-in or in first-run onboarding. */
    private fun watchIdle() {
        idleJob?.cancel()
        idleJob = scope.launch {
            while (isActive) {
                delay(15_000)
                val minutes = vault.autoLockMinutes
                if (screenOff()) lock()
                else if (minutes > 0 && (!locked || ownerChecked || onboarding) && System.currentTimeMillis() - lastTouch > minutes * 60_000L) lock()
            }
        }
    }

    /** Any touch or key press counts as activity for auto-lock. */
    fun touch() {
        lastTouch = System.currentTimeMillis()
        sleptAtTouch = slept()
    }

    private val power = context.getSystemService(PowerManager::class.java)
    /** How long the CPU has slept since boot: it grows only while it sleeps, which Android lets it do only with the screen off. */
    private fun slept() = android.os.SystemClock.elapsedRealtime() - android.os.SystemClock.uptimeMillis()
    private var sleptAtTouch = slept()
    /**
     * The screen is off, or the phone slept since the last touch. Android 14 and later hold the screen-off broadcast
     * ([App]) back from a cached process until it runs again, a few milliseconds after its screen or Autofill's
     * request starts, so what hands out secrets right away doesn't wait for it.
     */
    private fun screenOff() = !power.isInteractive || slept() - sleptAtTouch > 1_000

    /** Set while a file picker, share sheet or print dialog is up, so "lock immediately" doesn't fire for it. */
    var external = false

    /** Plaintext's activities on screen: the main one, the Autofill picker, or both side by side in split screen. */
    private var started = 0

    /** The app went to the background: lock now if set to, or if it's been idle long enough on return. */
    fun backgrounded(changing: Boolean) {
        started = maxOf(0, started - 1)
        // Rotated, or the other activity is still on screen: not in the background yet.
        if (changing || started > 0) return
        // A save from Autofill left unfinished: its password doesn't stay in memory. Not while the unlock waits on the browser (security key).
        if (!external) autofillSave = null
        if ((vault.autoLockMinutes == 0 && !external) || screenOff()) lock()
    }
    fun foregrounded() {
        // Another screen than the one a hand-off waits for (the app itself, say): lock first.
        if (handoff != null) dropHandOff()
        external = false
        lockIfIdle()
        started++
        // Back from the browser after paying for a plan, say: pick up what changed meanwhile.
        syncAll()
    }

    /**
     * Lock if idle for longer than the auto-lock time. The idle timer doesn't tick while the process
     * is frozen, so anything that hands out secrets from the background (Autofill) checks this first.
     */
    fun lockIfIdle() {
        // A hand-off the timer didn't end (the process was frozen).
        if (handoff != null && android.os.SystemClock.elapsedRealtime() >= handoffUntil) dropHandOff()
        if (screenOff()) return lock()
        // "Immediately" never idle-locks a Plaintext screen still in sight (split screen, say): it locks once out of sight.
        if (vault.autoLockMinutes == 0 && started > 0) return
        // "Immediately" skips the lock while a picker or share sheet is up; back after more than 5 minutes locks anyway.
        val minutes = vault.autoLockMinutes.takeIf { it > 0 } ?: 5
        if ((!locked || ownerChecked || onboarding) && System.currentTimeMillis() - lastTouch > minutes * 60_000L) lock()
    }

    /**
     * "Immediately", skipped for a picker or share sheet, and another app asks Autofill: Plaintext is out of
     * sight, so it answers as locked. Not locked here: that would wipe a shared file before the app reads it.
     */
    val outOfSight get() = vault.autoLockMinutes == 0 && external && !locked

    /** The [handOff] waiting for the passkey sheet's next screen, and until when (elapsed realtime). */
    private var handoff: String? = null
    private var handoffUntil = 0L

    /**
     * "Immediately", and the passkey sheet's unlock hands its list back to the system: an entry picked from that list
     * (its pin carries [nonce]) opens Plaintext again, so it stays unlocked, out of sight, for that screen only, a minute
     * at most. Any other screen of Plaintext's opening first locks it (see [takeHandOff], [foregrounded]).
     */
    fun handOff(nonce: String) {
        // Another Plaintext screen still up (split screen) keeps it unlocked anyway: no hand-off, so a dropped one can always lock.
        if (vault.autoLockMinutes != 0 || locked || started > 1) return
        external = true
        autofillSave = null
        handoff = nonce
        handoffUntil = android.os.SystemClock.elapsedRealtime() + 60_000
        scope.launch {
            delay(60_000)
            if (handoff == nonce) dropHandOff()
        }
    }

    /** Whether the [handOff] waits for the screen an entry pinned [nonce] opens. Taken (or dropped, locking) either way. */
    fun takeHandOff(nonce: String?): Boolean {
        val ok = handoff != null && nonce == handoff && android.os.SystemClock.elapsedRealtime() < handoffUntil
        if (ok) handoff = null else if (handoff != null) dropHandOff()
        return ok
    }

    /** A [handOff] nobody took: lock, as "Immediately" would have when the sheet's unlock screen closed. */
    private fun dropHandOff() {
        handoff = null
        external = false
        lock()
    }

    fun lock() {
        cancelKeyStep()
        // The lock screen's sign-in may have opened an account (not in [accounts] while locked): close it too.
        val owner = ownerChecked
        ownerChecked = false
        toast = null
        // First run: the new account is open (not in [accounts] before onboarding ends) and its Secret Key on screen.
        // Off to the lock screen, as any other lock.
        val setup = onboarding
        onboarding = false
        if (locked && accounts.isEmpty() && opening == 0 && !owner && !setup) {
            // A first run's signup in flight: nothing is open yet, and [addAccount] sends it to the lock screen once it's back.
            if (adding > 0) { epoch++; lockWaiting = true }
            return
        }
        epoch++
        abandonSetup()
        // Without a stored session the next unlock signs in again, so end these.
        core.lock(!sessionsStored)
        clearScreen()
    }

    /** What a lock leaves on screen: nothing open, nothing shown. */
    private fun clearScreen() {
        autofillSave = null
        reviewing = null
        leaving = null
        purging = null
        if (banner == bannerUnsent?.text || banner == bannerLeave?.text) banner = null
        bannerUnsent = null
        bannerLeave = null
        idleJob?.cancel()
        accounts = emptyList(); items = emptyList(); vaults = emptyList(); watch = emptyList()
        inbox = emptyMap(); breached = emptyMap()
        stack.clear()
        tab = Tab.Items
        filter = Filter.All
        query = ""
        Clipboard.clear(context)
        wipeCache()
        locked = true
    }

    /** Opened attachments are decrypted into the cache; they go on lock and sign-out. */
    fun wipeCache() {
        File(context.cacheDir, "open").deleteRecursively()
    }

    /**
     * Sign out of one account. A locked one's server session ends too when [withStored] (right after a biometric prompt).
     * [deleted]: the core deleted the account and its copies already, so the server has nothing left to end.
     */
    fun signOut(id: String, withStored: Boolean = false, deleted: Boolean = false) = scope.launch {
        val server = known(id)?.server ?: return@launch
        if (!deleted && !maySignOut(id)) return@launch
        // Replaced sessions not ended yet go too.
        val replaced = vault.sessionIds(id)
        val stored = if (withStored) withContext(Dispatchers.IO) { runCatching { vault.session(id) }.getOrNull() } else null
        // Forgotten here first: the server may take a while, and the app may be killed meanwhile.
        vault.forget(id)
        storeKnown(known.filter { it.id != id })
        // The last of the others gone: nothing is left to confirm the rest against.
        storeUnconfirmed(if (known.all { it.id in unconfirmed }) emptySet() else unconfirmed - id)
        // Again after a store still running (making the key can take seconds), which would put the session back.
        launch { withContext(keystore) { vault.forgetSession(id) } }
        // The last one: the app is locked from here, as on first run, while the call below still uses the open
        // account. Not with lock(), which would close it, and later would cut short a sign-in started meanwhile.
        // Work started before (a leave, a discard, a sign-in) is cut short as by a lock, so nothing it shows lands here.
        if (known.isEmpty()) {
            toast = null
            epoch++
            clearScreen()
        }
        withContext(Dispatchers.IO) {
            if (!deleted) core.signOut(id, server, stored, replaced)
            stored?.accountKey?.fill(0)
        }
        inbox = inbox - id
        wipeCache()
        // Locked (the lock screen, or the last account gone): the lists stay empty.
        if (locked) return@launch
        reload()
        if (known.isNotEmpty() && accounts.isEmpty()) lock()
    }

    // ----- Data -----

    /** Re-read lists from Rust's in-memory copies: cheap, no network. */
    fun reload() {
        accounts = core.accounts()
        // The dialog describes the warning it opened on: one that now reads differently
        // (no longer shared, say) or is gone needs a new review.
        reviewing?.let { r -> if (warning(r.account, r.vault) != r.warning) reviewing = null }
        vaults = core.vaults()
        watch = core.watchtower()
        val all = { archived: Boolean -> core.items(null, null, query, archived) }
        var list = when (val f = filter) {
            is Filter.Vault -> core.items(f.account, f.id, query, false)
            Filter.Archive -> all(true)
            Filter.Trash -> core.trashedItems(query)
            Filter.Favorites -> all(false).filter { it.favorite }
            Filter.All -> all(false)
        }
        if (vault.sortRecent && filter != Filter.Trash) list = list.sortedByDescending { it.updated }
        items = list
        version++
    }

    /** A sync was asked for while one ran (an unlock, say): run it again once that one ends. */
    private var syncAgain = false
    /** A pull to refresh asked for this sync: an unreachable server is said too, not only kept quiet. */
    private var syncAsked = false

    fun syncAll(asked: Boolean = false) {
        if (locked) return
        if (asked) syncAsked = true
        if (syncing) { syncAgain = true; return }
        syncing = true
        // Only a sync that began before a drop can bring its entry back; one that begins now asks the server afresh.
        droppedInbox.clear()
        syncAgain = false
        val e = epoch
        scope.launch {
            val ids = accounts.map { it.id }
            val results = ids.map { id ->
                async(Dispatchers.IO) {
                    try {
                        core.sync(id)
                        Triple(id, null, runCatching { core.inbox(id) }.getOrNull())
                    } catch (e: Exception) {
                        // The server ended this session: drop it here too (the password signs in again).
                        // Keep this device's copies: they hold the rollback guard and pins. Its stored session goes now,
                        // not after the slowest account's sync, when a password unlock may have stored a new one.
                        // On the Keystore's queue, after a store already waiting there that would put it back.
                        if (e is PlaintextException.SignedOut) { core.forget(id); scope.launch(keystore) { vault.forgetSession(id) } }
                        Triple(id, e, null)
                    }
                }
            }.awaitAll()
            var first: Exception? = null
            val asked = syncAsked
            syncAsked = false
            val box = inbox.toMutableMap()
            for ((id, err, entries) in results) {
                if (entries != null) box[id] = entries.filter { it.id !in droppedInbox }
                when (err) {
                    null, is PlaintextException.Locked -> {}
                    is PlaintextException.Network -> if (asked) first = first ?: err
                    // Named: a biometric unlock opens every account before this sync finds which one was signed out.
                    is PlaintextException.SignedOut -> first = first ?: known(id)?.let { UserError("${it.name} was signed out. Enter its password to sign in again.") } ?: err
                    else -> first = first ?: err
                }
            }
            if (!locked) inbox = box
            syncing = false
            // Locked meanwhile (by hand, or the last account signed out): nothing shows over the lock screen.
            val lockedMeanwhile = epoch != e
            if (!locked) reload()
            // Now that the plans are fresh, purchases its server hasn't heard of yet can find their accounts.
            if (!locked) play?.resend()
            // The server signed this device out of its only open account: that lock still says why.
            if (accounts.isEmpty() && !locked) lock()
            if (first != null) { if (!lockedMeanwhile) show(first!!) } else showProblems()
            if (syncAgain) syncAll()
        }
    }

    /** What the sync couldn't do (vaults that didn't verify, a damaged copy, a vault to leave). */
    private fun showProblems() {
        dropStaleBanner()
        val all = accounts.flatMap { a -> a.problems.indices.map { i -> Triple(a.id, a.problems[i], a.problemVaults[i] to a.problemUnsent[i]) } }
        // The banner shows one at a time, each in turn: the same one every time would
        // hide the rest (a vault that didn't verify, or another's Review).
        // A warning still up goes first: the problems show after it's dismissed, with the next sync.
        if (all.isEmpty() || warningUp) return
        val (account, p, vaults) = all[problemTurn++ % all.size]
        val text = problemText(p)
        banner = text
        bannerLeave = vaults.first?.let { Unsent(text, account, it) }
        bannerUnsent = vaults.second?.let { Unsent(text, account, it) }
    }

    /** A banner whose Review or Leave no longer applies goes. */
    private fun dropStaleBanner() {
        // Sent after all (made a writer again) or dropped elsewhere.
        bannerUnsent?.let { u -> if (u.text == banner && accounts.none { it.id == u.account && u.vault in it.problemUnsent }) banner = null }
        // Left (here or elsewhere), or no longer a problem.
        bannerLeave?.let { l -> if (l.text == banner && accounts.none { it.id == l.account && l.vault in it.problemVaults }) banner = null }
    }

    /** The client's text can end with a CLI hint; the app has its own Verify screen and Leave action. */
    fun problemText(p: String) = p.substringBefore(" (plaintext ").replaceFirstChar { it.uppercase() }

    /** Ask the server what leaving would do, to confirm (see [leave]). */
    fun askLeave(account: String, vault: String) {
        val e = epoch
        track("leave/$account/$vault") {
            try {
                val check = call { it.leaveCheck(account, vault) }
                // Left meanwhile (a second tap, or a sync since): nothing to ask.
                val here = vault(account, vault) != null || account(account)?.problemVaults?.contains(vault) == true
                if (epoch == e && here) leaving = LeaveRequest(account, vault, check)
            } catch (x: Exception) {
                if (epoch == e) show(x)
            }
        }
    }

    /** Stop using a vault, with your agents. It's deleted if nobody else uses it. */
    fun leave(r: LeaveRequest) {
        // A second tap before the dialog closes.
        if (leaving != r) return
        leaving = null
        // A problem about the vault shown on the banner goes with it (the client drops them all).
        val shown = banner
        fun isProblem(b: String?) = account(r.account)?.problems?.any { problemText(it) == b } == true
        // (Or the banner offered this leave, though a sync since cleared its problem.)
        val wasProblem = isProblem(shown) || bannerLeave.let { it != null && it.text == shown && it.account == r.account && it.vault == r.vault }
        val e = epoch
        track("leave/${r.account}/${r.vault}") {
            try {
                call { it.leaveVault(r.account, r.vault) }
                // Locked meanwhile: nothing shows over the lock screen.
                if (epoch != e) return@track
                reloadAfterLeave(r)
                if (wasProblem && banner == shown && !isProblem(shown)) banner = null
                // (A sync during the leave may have shown its problem anew.)
                dropStaleBanner()
                if (banner == null) showProblems()
                flash("Left ${r.check.name ?: "the vault"}")
            } catch (x: Exception) {
                if (epoch != e) return@track
                // The server may have taken the leave before a local save failed.
                reloadAfterLeave(r)
                show(x)
            }
        }
    }

    /** Re-read, and off the vault's screen and filter if it's gone. */
    private fun reloadAfterLeave(r: LeaveRequest) {
        reload()
        if (vault(r.account, r.vault) != null) return
        stack.removeAll { it == Route.Vault(r.account, r.vault) || it == Route.Activity(r.account, r.vault) }
        if (filter == Filter.Vault(r.account, r.vault)) { filter = Filter.All; reload() }
    }

    /** Show what dropping a vault's unsent changes would lose (see [discard]). */
    fun review(u: Unsent) {
        val e = epoch
        track("review/${u.account}/${u.vault}") {
            // Locked meanwhile: nothing opens over the lock screen, an error neither.
            try {
                val changes = call { it.unsentChanges(u.account, u.vault) }
                // Its warning gone meanwhile (a sync cleared it): nothing to review.
                val w = warning(u.account, u.vault)
                if (epoch == e && w != null) reviewing = UnsentRequest(u.account, u.vault, changes, w)
            } catch (x: Exception) {
                if (epoch == e) show(x)
            }
        }
    }

    /** The sync warning that offers to drop this vault's unsent changes, if any. */
    private fun warning(account: String, vault: String) =
        accounts.firstOrNull { it.id == account }?.let { a -> a.problems.zip(a.problemUnsent).firstOrNull { it.second == vault }?.first }

    fun discard(r: UnsentRequest) {
        // A second tap before the dialog closes.
        if (reviewing != r) return
        reviewing = null
        // Its banner goes at once, so it can't be confirmed twice.
        if (bannerUnsent.let { it != null && it.account == r.account && it.vault == r.vault && it.text == banner }) banner = null
        val e = epoch
        track("discard/${r.account}/${r.vault}") {
            try {
                val n = call { it.discardChanges(r.account, r.vault) }.toInt()
                // Locked meanwhile: nothing shows over the lock screen.
                if (epoch != e) return@track
                reload()
                if (banner == null) showProblems()
                flash(if (n == 0) "Nothing was left to drop" else "Dropped $n unsent change${if (n == 1) "" else "s"}")
            } catch (x: Exception) {
                if (epoch != e) return@track
                reload()
                show(x)
            }
        }
    }

    val inboxCount get() = inbox.values.sumOf { l -> l.count { it.id.isNotEmpty() } }

    /** Inbox entries saved or dismissed here: gone from the server, so a sync that started before can't bring them back. */
    private val droppedInbox = mutableSetOf<String>()

    fun dropInbox(account: String, id: String) {
        droppedInbox += id
        inbox = inbox + (account to inbox[account].orEmpty().filter { it.id != id })
    }

    fun vault(account: String, id: String) = vaults.firstOrNull { it.accountId == account && it.id == id }

    /** Where a new item goes: the selected vault if writable, else the default vault of its (or the first) account. */
    fun newItemTarget(): Pair<String, String>? {
        (filter as? Filter.Vault)?.let { f ->
            val v = vault(f.account, f.id)
            if (v?.role != null && v.role != Role.READER) return f.account to f.id
        }
        val acct = (filter as? Filter.Vault)?.account ?: accounts.firstOrNull()?.id ?: return null
        val d = vaults.firstOrNull { it.accountId == acct && it.isDefault } ?: return null
        return acct to d.id
    }

    fun newItem(kind: String) {
        val (a, v) = newItemTarget() ?: run { say("There's no vault you can add items to yet."); return }
        val data = itemTemplate(kind)
        if (kind == "login" || kind == "password") data.password = generateFor(context, GenScope.Item, prefill = true)
        push(Route.Edit(a, v, null, data))
    }

    /** A login the system's Autofill asked to save: it opens in the editor once unlocked (see [Root]). */
    var autofillSave by mutableStateOf<AutofillSave?>(null)

    fun openAutofillSave() {
        val s = autofillSave ?: return
        if (locked || vaults.isEmpty()) return
        autofillSave = null
        // A new password for a login saved here (with the same username, in a vault we may change) updates that one.
        // Never one in a vault a stranger shared (nobody is asked before being added to one, so a login there with
        // this username could be bait for the password), and one in a vault nobody else is in comes first.
        val same = core.loginsFor(s.target).filter { it.kind == "login" && vault(it.accountId, it.vaultId).let { v -> v != null && v.trusted && v.role != null && v.role != Role.READER } }
            .sortedByDescending { (vault(it.accountId, it.vaultId)?.members?.size ?: 2) <= 1 }
            .mapNotNull { i -> runCatching { core.item(i.accountId, i.vaultId, i.id) }.getOrNull()?.let { i to it } }
            // A change-password form often has no username: its current password tells the login apart.
            .filter { (_, d) -> d.username == s.username || (s.username.isEmpty() && s.old != null && d.password == s.old) }
        val (login, sibling) = saveInto(s, same, { it.second.urls }, { it.second.password }) ?: return flash("Already saved in Plaintext")
        login?.let { (i, d) ->
            d.password = s.password
            if (sibling) d.urls = d.urls + s.target
            push(Route.Edit(i.accountId, i.vaultId, i.id, d))
            return
        }
        val (a, v) = newItemTarget() ?: return say("There's no vault you can add items to yet.")
        push(Route.Edit(a, v, null, itemTemplate("login").apply { title = s.title; username = s.username; password = s.password; urls = listOf(s.target) }))
    }

    fun edit(ref: ItemRef) {
        val data = runCatching { core.item(ref.account, ref.vault, ref.item) }.getOrNull() ?: return
        push(Route.Edit(ref.account, ref.vault, ref.item, data))
    }

    fun summary(ref: ItemRef): ItemSummary? =
        (core.items(ref.account, ref.vault, "", false) + core.items(ref.account, ref.vault, "", true) + core.trashedItems("")).firstOrNull { it.ref == ref }

    fun setFlags(ref: ItemRef, favorite: Boolean, archived: Boolean) = act("flags/${ref.key}") {
        call { it.setFlags(ref.account, ref.vault, ref.item, favorite, archived) }
        reload()
    }

    /** Deleting moves the item to Recently Deleted, with Undo on the toast instead of asking first. */
    fun delete(ref: ItemRef, title: String) = act("delete/${ref.key}") {
        val e = epoch
        call { it.trashItem(ref.account, ref.vault, ref.item) }
        // Locked meanwhile (offline, the call can wait out a timeout): nothing to show.
        if (epoch != e) return@act
        stack.removeAll { it is Route.Item && it.ref == ref }
        reload()
        flash("Moved ${title.ifEmpty { "Untitled" }} to Recently Deleted") { restore(ref) }
    }

    /** Bring an item back from Recently Deleted. */
    fun restore(ref: ItemRef) = act("restore/${ref.key}") {
        call { it.restoreItem(ref.account, ref.vault, ref.item) }
        reload()
    }

    /** Delete an item in Recently Deleted for good ([purging], once confirmed). */
    fun deleteForGood(ref: ItemRef) = act("purge/${ref.key}") {
        call { it.purgeItem(ref.account, ref.vault, ref.item) }
        stack.removeAll { it is Route.Item && it.ref == ref }
        reload()
    }

    /** Copy one field of an item from a list row. */
    fun copyField(ref: ItemRef, which: String) {
        val d = runCatching { core.item(ref.account, ref.vault, ref.item) }.getOrNull() ?: return
        when (which) {
            "username" -> if (d.username.isNotEmpty()) copy(d.username, "Username", sensitive = false)
            "totp" -> totpCode(d.totp)?.let { copy(it.code, "One-time code") }
            else -> if (d.password.isNotEmpty()) copy(d.password, "Password")
        }
    }

    /** Only the first five characters of each password's SHA-1 leave the device. */
    suspend fun runBreachCheck() {
        val e = epoch
        val found = mutableMapOf<String, ULong>()
        val seen = mutableMapOf<String, ULong>()
        for (s in withContext(Dispatchers.IO) { core.breachItems() }) {
            // Read now, not when listed: one that has become the account password meanwhile is skipped too.
            val pw = withContext(Dispatchers.IO) { core.breachPassword(s.accountId, s.vaultId, s.id) } ?: continue
            // Stops at the first failed lookup: offline, each of the rest would wait out its own timeout.
            val n = seen[pw] ?: try {
                withContext(Dispatchers.IO) { breachCount(pw) }
            } catch (_: PlaintextException.Network) {
                throw UserError("Couldn't reach Have I Been Pwned, so the breach check didn't finish. Check your connection and try again.")
            }.also { seen[pw] = it }
            if (n > 0u) found[s.ref.key] = n
        }
        // Locked meanwhile: the items after the lock were skipped, so this count would be short.
        if (epoch == e) breached = found
    }

    companion object {
        /** See [Model.restricted]: kept apart so a test can check it. */
        fun isRestricted(known: List<String>, open: List<String>, unconfirmed: Set<String>) =
            known.any { it !in unconfirmed } && open.all { it in unconfirmed }

        /** What [confirmOpen] confirms: the open [unconfirmed] accounts, but not one whose lock-screen add is unfinished. */
        fun toConfirm(open: List<String>, unconfirmed: Set<String>, unfinished: String?) =
            open.filter { it in unconfirmed && it != unfinished }

        /** The [running] key of a biometrics setting change. */
        const val BIOMETRICS = "biometrics"

        fun deviceName(c: Context): String =
            Settings.Global.getString(c.contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL
    }
}
