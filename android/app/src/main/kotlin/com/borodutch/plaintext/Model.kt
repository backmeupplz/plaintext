package com.borodutch.plaintext

import android.app.Activity
import android.content.Context
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import android.security.keystore.KeyPermanentlyInvalidatedException
import androidx.compose.foundation.ScrollState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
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
import uniffi.plaintext_ffi.AgentApproval
import uniffi.plaintext_ffi.AgentEvent
import uniffi.plaintext_ffi.AgentInfo
import uniffi.plaintext_ffi.DuplicateGroup
import uniffi.plaintext_ffi.Finding
import uniffi.plaintext_ffi.ImportFormat
import uniffi.plaintext_ffi.ImportResult
import uniffi.plaintext_ffi.InboxEntry
import uniffi.plaintext_ffi.ItemData
import uniffi.plaintext_ffi.ItemKey
import uniffi.plaintext_ffi.ItemLink
import uniffi.plaintext_ffi.ItemSummary
import uniffi.plaintext_ffi.LeaveCheck
import uniffi.plaintext_ffi.LoginResult
import uniffi.plaintext_ffi.MergePreview
import uniffi.plaintext_ffi.MoveListener
import uniffi.plaintext_ffi.MoveStep
import uniffi.plaintext_ffi.NoticeInfo
import uniffi.plaintext_ffi.PeoplePage
import uniffi.plaintext_ffi.PlaintextApp
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.ReusedGroup
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.UnlockData
import uniffi.plaintext_ffi.UnsentChanges
import uniffi.plaintext_ffi.VaultInfo
import uniffi.plaintext_ffi.WatchItem
import uniffi.plaintext_ffi.breachCount
import uniffi.plaintext_ffi.feedback
import uniffi.plaintext_ffi.itemKinds
import uniffi.plaintext_ffi.ownKind
import uniffi.plaintext_ffi.TemplateData
import uniffi.plaintext_ffi.codeSetup
import uniffi.plaintext_ffi.itemLink
import uniffi.plaintext_ffi.itemTemplate
import uniffi.plaintext_ffi.splitAddress
import uniffi.plaintext_ffi.newItemId
import uniffi.plaintext_ffi.sessionId
import uniffi.plaintext_ffi.setNewLoginsExact
import uniffi.plaintext_ffi.totpCode
import java.io.File
import java.security.UnrecoverableKeyException

/** An error worded for people, raised by the app itself. */
class UserError(message: String) : Exception(message)

/** The sentence to show: written in Rust, so every app says the same, and translated by lookup (one that carries a
 *  value stays English). A [UserError] is already in the app's language. */
fun errorText(e: Throwable): String = when (e) {
    is PlaintextException -> t(e.message ?: "")
    is UserError -> e.message ?: ""
    else -> t("Something went wrong. Try again.")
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
    /** What's near this phone (DESIGN "Locations and Nearby"). */
    data object Nearby : Filter
    data object Archive : Filter
    data object Trash : Filter
    data class Vault(val account: String, val id: String) : Filter
    /** One kind of item (`login`), or the items with one tag. */
    data class Kind(val id: String) : Filter
    data class Tag(val name: String) : Filter
}

/** A move of many items (UI.md "Selecting many"), as its dialog shows it: the step it's at, then how it went. */
class Moving(val name: String, val count: Int) {
    var step by mutableStateOf<MoveStep>(MoveStep.Checking)
    /** What it did, once done, and the items it couldn't move. */
    var result by mutableStateOf<String?>(null)
    var failures by mutableStateOf(listOf<String>())
    /** Its dialog is up: *Close* leaves the move running, and a toast says how it went. */
    var shown by mutableStateOf(true)
}

enum class Tab { Items, Watchtower, Inbox, Settings }

/** Screens pushed over the tabs. */
sealed interface Route {
    /** An item's editor or a template's, which a wide window opens in a dialog. */
    val isEditor get() = this is Edit || this is Template
    data class Item(val ref: ItemRef) : Route
    /** [fresh]: it opens with something nobody has saved yet (a password Autofill caught), typed or not. */
    data class Edit(val account: String, val vault: String, val item: String?, val data: ItemData, val fresh: Boolean = false) : Route {
        /** The half-filled form and a new item's id, kept here rather than in the editor so a rotation or a fold that
         *  moves the editor between a dialog and the screen keeps them. In memory only, never in saved state. */
        val start = data.copy(sections = splitAddress(data.kind, data.sections)) // a card's address in separate fields
        var draft by mutableStateOf(start)
        val newId: String by lazy { newItemId() }
        /** A save on its way, and the last one's error. */
        var busy by mutableStateOf(false)
        var error by mutableStateOf<String?>(null)
        /** An SSH key is being made: saving now would leave it out. */
        var making by mutableStateOf(false)
    }
    /** A template to make ([fresh]) or change, in the vault [at] (account, vault id) unless another is picked. */
    data class Template(val at: Pair<String, String>, val data: TemplateData, val fresh: Boolean) : Route {
        /** As typed so far, and where it goes, kept here for a rotation or a fold, as [Edit]'s. */
        var draft by mutableStateOf(data)
        var place by mutableStateOf(at)
        var busy by mutableStateOf(false)
        var error by mutableStateOf<String?>(null)
    }
    data object Vaults : Route
    data class Vault(val account: String, val id: String) : Route
    data class Activity(val account: String, val vault: String) : Route
    data class Verify(val account: String, val username: String) : Route
    data object Agents : Route
    /** An agent's page. The activity pages Load more brought ([older], [more]) live here, so a fold or a rotation
     *  that moves the page between panes keeps them. */
    data class Agent(val account: String, val name: String) : Route {
        var older by mutableStateOf(listOf<AgentEvent>())
        var more by mutableStateOf<Boolean?>(null)
    }
    data object Import : Route
    data object Export : Route
    data class AddDevice(val account: String) : Route
    data class Account(val account: String) : Route
    data object Security : Route
    data object AddAccount : Route
    /** The People page, as last read: shown while it's read again, and what [Person] shows someone from. [scroll]: back
     *  from someone's page is where you were. */
    data class People(val account: String) : Route {
        var page by mutableStateOf<PeoplePage?>(null)
        var error by mutableStateOf<String?>(null)
        var reads = 0
        val scroll = ScrollState(0)
    }
    data class Person(val people: People, val name: String) : Route
    data class Links(val account: String) : Route
    /** A one-time code's [link] was opened: which login it goes in. */
    data class Code(val link: String) : Route
}

/** The vault the banner's problem ([text]) names: to leave, or whose unsent changes it offers to drop. */
data class Unsent(val text: String, val account: String, val vault: String)

/** A vault to leave, once the person confirms. */
data class LeaveRequest(val account: String, val vault: String, val check: LeaveCheck) {
    /** Nobody else is in it, so leaving deletes it. */
    val deletes get() = check.others?.isEmpty() == true
}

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
        .apply { setSiteIcons(vault.siteIcons) } // off in Rust until the app says
    init { setNewLoginsExact(vault.newExact) }
    /** Settings' "Website icons" ([useSiteIcons]). */
    var siteIcons by mutableStateOf(vault.siteIcons)
        private set
    /** The website icons fetched since the last unlock. */
    val icons = SiteIcons(this)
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
    /** The items with a finding dismissed, for Watchtower's Dismissed group with Show again. */
    var dismissed by mutableStateOf(listOf<WatchItem>())
    /** Items that look like copies of each other, a group in one vault each. */
    var duplicates by mutableStateOf(listOf<DuplicateGroup>())
    /** The reused passwords, a group of items each. */
    var reused by mutableStateOf(listOf<ReusedGroup>())
    /** The list Watchtower is to open at ([showInWatchtower]), until it has. */
    var watchAt by mutableStateOf<Finding?>(null)
    var inbox by mutableStateOf(mapOf<String, List<InboxEntry>>())
    /** Your agents' sessions waiting to be let into a vault set to Ask me first, by account ([pollApprovals]). */
    var approvals by mutableStateOf(mapOf<String, List<AgentApproval>>())
    /** Each account's agents as last read ([loadAgents]): what Agents and an agent's page show. */
    var agents by mutableStateOf(mapOf<String, List<AgentInfo>>())
    /** Passwords found in breaches, by item key, once the check ran. */
    var breached by mutableStateOf(mapOf<String, ULong>())
    /** [breached] is a finished check's (none found is a result too), though the list of breached sites may not have come. */
    var breachCounted by mutableStateOf(false)
    /** The list of breached sites is here, so [watch] knows of them. */
    var sitesKnown by mutableStateOf(false)

    var filter: Filter by mutableStateOf(Filter.All)
    /** The kinds and tags the vaults hold outside Archive, each with how many: the vault menu's rows. */
    var kinds by mutableStateOf(listOf<Pair<String, Int>>())
    /** For someone's own kinds in [kinds]: the icon their items have. */
    var ownIcons by mutableStateOf(mapOf<String, String>())
    var tags by mutableStateOf(listOf<Pair<String, Int>>())
    /** An item outside Archive has a location Nearby could find it by: without one, the menu doesn't offer Nearby. */
    var hasPlaces by mutableStateOf(false)
    /** Nearby's position and how asking for it stands, only while that list is the one shown, and how far away its items
     *  are. [nearTurn] goes up to look again. */
    var fix by mutableStateOf(Fix.Looking)
    var here by mutableStateOf<Position?>(null)
    var distances by mutableStateOf(mapOf<ItemRef, Double>())
    var nearTurn by mutableStateOf(0)
    /** The [nearTurn] already looked for. */
    var nearLooked = -1
    private var looking: Job? = null
    /** Selecting many (UI.md "Selecting many"), and the items picked. */
    var selecting by mutableStateOf(false)
    var picked by mutableStateOf(setOf<ItemRef>())
    /** A move of many on its way or just done, for its dialog. */
    var moving by mutableStateOf<Moving?>(null)
    /** Warnings for after the unlock, each with the account it's about: a lock cut a move of many short, or a Save. */
    private val heldWarnings = linkedSetOf<Pair<String, String>>()
    private fun hold(account: String, text: String) { heldWarnings += account to text }
    /** A Save a lock came in on that the core couldn't keep all the same (`keep_locked`: signed out meanwhile, say), with
     *  the editor gone already: said once [account] opens again, or now if it's open. */
    fun saveCutOff(account: String) {
        val said = t("Plaintext locked before your last change was saved. Make it again.")
        if (locked || account(account) == null) hold(account, said) else warn(said)
    }
    var query by mutableStateOf("")
    var tab by mutableStateOf(Tab.Items)
    val stack = mutableStateListOf<Route>()

    var toast by mutableStateOf<Toast?>(null)
    /** Bumped by a finished copy or save ([wentWell]), 0 once the rating dialog was decided on: [Root] asks once the toast
     *  is gone. */
    var rateTurn by mutableIntStateOf(0)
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
            flash(t("No mail app opened, so the address and details are copied: paste them into an email."), long = true)
        }
    }

    /** [what]: a label in the app's language ("Password"), or the field's own. */
    fun copy(text: String, what: String, sensitive: Boolean = true) {
        Clipboard.copy(context, text, sensitive, vault.clipboardSeconds, scope)
        flash(t("{label} copied", "label" to what))
    }

    /** Something the person came for is done: the moment the rating dialog may follow (UI.md "Rating"). */
    fun wentWell() { rateTurn++ }

    /** The toast of what went well is gone: Google Play's rating dialog, if it may come up now. One try for each [wentWell]. */
    fun askToRate(activity: Activity) {
        val turn = rateTurn
        val play = play
        if (turn == 0) return
        if (play == null || !mayRate(activity)) { rateTurn = 0; return }
        // Google Play may take a while to answer: whatever came up, or a leave or lock (which end the turn), still stops it.
        play.askToRate(activity) { answered ->
            (answered && rateTurn == turn && mayRate(activity)).also {
                if (it) RatingPrompt.asked(context)
                if (rateTurn == turn) rateTurn = 0
            }
        }
    }

    /** The item list or an item is in front with nothing over it, and it's time ([RatingPrompt]). */
    private fun mayRate(activity: Activity) =
        // An open dialog, menu or notification shade has the window's focus.
        activity.hasWindowFocus() && !locked && !onboarding && banner == null && toast == null &&
            stack.all { it is Route.Item } && (stack.isNotEmpty() || tab == Tab.Items) &&
            accounts.none { it.plan?.lapsed == true } && RatingPrompt.due(context, kinds.sumOf { it.second })

    /** The main screen, while it's in front: moves the app to the back, false when Android didn't. */
    var toBack: (() -> Boolean)? = null
    /** Out of the way to paste what was just copied: "Immediately" locks, but keeps the copy. */
    private var leavingToPaste = false

    /** Copy one of an item's values: with *Minimize after copying* on, the app then goes to the back, so the person can
     *  paste at once. [leave]: not for a tap on the field itself, only for a copy button, menu or shortcut. */
    fun copyValue(text: String, what: String, sensitive: Boolean = true, leave: Boolean = true) {
        copy(text, what, sensitive)
        wentWell()
        if (leave && vault.minimizeAfterCopy) leavingToPaste = toBack?.invoke() == true
    }

    /** A value the generator made was used: it goes into the history (DESIGN "Generated values"). */
    fun generated(value: String, username: Boolean, site: String) = act { call { it.recordGenerated(value, username, site) } }

    fun push(r: Route) = stack.add(r)
    /** A screen opened from the list or Settings: on a wide screen they stay beside it, so it replaces what the
     *  other pane shows rather than piling up (on a phone the stack is empty whenever the list shows). The one it shows
     *  already stays: an equal [Route.People] would be a new one that nothing reads. */
    fun open(r: Route) { if (stack.lastOrNull() == r) return; stack.clear(); stack.add(r) }
    fun select(t: Tab) {
        // Nearby holds no position under another tab, and looks again on the way back; after a no, only when asked to.
        if (t != Tab.Items && filter == Filter.Nearby && fix != Fix.Denied) { leaveNearby(); requery() }
        tab = t
        stack.clear()
    }
    /** An item's *Show in Watchtower*: [f]'s list there. On a wide window the item stays open beside it ([beside]). */
    fun showInWatchtower(f: Finding, beside: Boolean) {
        val open = if (beside) stack.toList() else emptyList()
        select(Tab.Watchtower)
        stack.addAll(open)
        watchAt = f
    }
    fun pop() { if (stack.isNotEmpty()) stack.removeAt(stack.lastIndex) }

    // ----- Item links and related items (DESIGN "Related items and item links") -----

    /** An item link opened from anywhere, until an unlock and a closed editor let it show its item ([followLink]). */
    var link by mutableStateOf<String?>(null)
    /** [link]'s item is here and waits for the editor to close, which asks about its changes first. */
    var linkFound by mutableStateOf(false)
    /** A sync is looking for [link]'s item. */
    private var finding = false
    /** Open sheets and dialogs that mustn't go: work is running in them, or they show something once ([HoldLinks]). */
    var holding by mutableIntStateOf(0)
    /** An editor, the steps of adding an account, or a sheet that mustn't go: a link waits for it to close. */
    val linkWaits get() = holding > 0 || stack.any { it.isEditor || it == Route.AddAccount }

    /** An item link was opened: any page or program can do that, so all it does is show the item, after the unlock when
     *  locked. Or a one-time code's, which asks for the login it goes in ([Route.Code]) and is saved only by the editor. */
    fun openLink(l: String) {
        if (codeSetup(l) != null) link = l
        else if (l.startsWith("otpauth:", ignoreCase = true)) say(t("That isn't a one-time code setup."))
        else if (core.openItemLink(l) is ItemLink.Invalid) say(t("That isn’t a link to an item in Plaintext.")) else link = l
    }

    fun dropLink() { link = null; linkFound = false }

    /** Shows [link]'s item, once nothing holds it up ([Root]). Nothing is asked to close for one that isn't here. */
    fun followLink() {
        val l = link ?: return
        if (locked || onboarding || finding) return
        if (codeSetup(l) != null) {
            if (linkWaits) { linkFound = true; return }
            dropLink()
            endSelection()
            tab = Tab.Items
            return open(Route.Code(l))
        }
        (core.openItemLink(l) as? ItemLink.Found)?.let {
            if (linkWaits) { linkFound = true; return }
            dropLink()
            return showItem(it.item)
        }
        finding = true
        scope.launch {
            // It may be newer than what this phone has.
            try {
                syncAll()
                while (syncing) delay(100)
            } finally { finding = false }
            // Locked meanwhile: after the unlock.
            if (locked) return@launch
            // Another link opened meanwhile is looked for in turn.
            if (link == l && core.openItemLink(l) !is ItemLink.Found) {
                dropLink()
                return@launch say(t("That link’s item isn’t in your vaults here. It may have been deleted or moved, or its vault isn’t shared with you."))
            }
            followLink()
        }
    }

    /** Shows an item wherever it is, in the list that has it. */
    private fun showItem(s: ItemSummary) {
        endSelection()
        tab = Tab.Items
        if (items.none { it.ref == s.ref }) {
            query = ""
            choose(if (s.trashed > 0uL) Filter.Trash else if (s.archived) Filter.Archive else Filter.All)
        }
        open(Route.Item(s.ref))
    }

    /** Opens the editor with a code's [link] in it, over the login picked or, with no [ref], as a new login. */
    fun addCode(link: String, ref: ItemRef?) {
        val edit = if (ref == null) {
            val (a, v) = newItemTarget() ?: return say(t("There's no vault you can add items to yet."))
            val setup = codeSetup(link)
            Route.Edit(a, v, null, itemTemplate("login").apply { title = setup?.issuer.orEmpty(); username = setup?.account.orEmpty(); totp = link }, fresh = true)
        } else {
            val d = runCatching { core.item(ref.account, ref.vault, ref.item) }.getOrNull() ?: return
            open(Route.Item(ref)) // what the save goes back to, with the code to type into the site
            if (d.totp == link) return flash(t("Already saved in Plaintext"))
            val had = d.totp.isNotBlank()
            Route.Edit(ref.account, ref.vault, ref.item, d.apply { totp = link }, fresh = true).apply { if (had) error = t("This login already has a one-time code. Saving replaces it.") }
        }
        if (ref == null) open(edit) else push(edit)
    }

    fun copyLink(ref: ItemRef) {
        Clipboard.copy(context, itemLink(ref.vault, ref.item), sensitive = false, seconds = 0, scope = scope)
        flash(t("Link copied. It opens this item only for people who already have its vault."), long = true)
    }

    /** Link another item of the same vault to this one, or take the link off. */
    fun setRelated(ref: ItemRef, other: String, on: Boolean) = act("related/${ref.key}/$other") {
        call { it.setRelated(ref.account, ref.vault, ref.item, listOf(other), on) }
        reload()
    }

    // ----- Import -----

    /** The Import screen's steps and the import running, if any (UI.md "Import on Linux, Windows and in the web app"). */
    val imports = ImportFlow()

    /** Import, from Settings or an empty list: afresh, on the account of the vault in view, or the import still running.
     *  Only the item list shows a vault: from Settings, the one last picked there isn't in view. */
    fun openImport() {
        val shown = (filter as? Filter.Vault)?.takeIf { tab == Tab.Items }
        imports.reset(shown?.account ?: accounts.firstOrNull()?.id ?: "", shown)
        open(Route.Import)
    }

    /**
     * Import the file at [uri] into [account]: into [vault], or with null into its vaults of the same names (Credential
     * Exchange's into the default vault), telling [run] how it goes. The Import screen shows the outcome while it's up;
     * otherwise a toast and the banner say it. A lock doesn't stop an import already sent, so it says what happened
     * rather than dropping the result, since importing again adds the items twice.
     */
    fun import(account: String, format: ImportFormat, uri: android.net.Uri, vault: String?, run: ImportRun) {
        if ("import" in running) return flash(t("Still importing the last file"))
        imports.run = run
        // The run takes the summary's place: once it's over, the screen starts afresh rather than offer the file again.
        imports.preview = null
        val e = epoch
        track("import") {
            var bytes: ByteArray? = null
            var r: ImportResult? = null
            var failed: Exception? = null
            try {
                // Read again: the file may have changed since the summary read it (deleted, moved, grown).
                bytes = call { readImport(context, uri) }
                if (epoch == e) r = call { it.importItemsWithProgress(account, format, bytes, vault, run.watch) }
            } catch (x: CancellationException) {
                throw x
            } catch (x: Exception) {
                failed = x
            } finally { bytes?.fill(0) }
            val lockedSince = epoch != e
            // Locked meanwhile, the screen is gone; otherwise it shows the outcome if it's still up.
            val shown = !lockedSince && Route.Import in stack && imports.run === run
            if (!shown && imports.run === run) imports.run = null
            if (!locked) reload()
            when {
                // Locked before anything was sent.
                lockedSince && bytes == null || lockedSince && r == null && failed == null -> {}
                lockedSince && r != null -> {
                    // Said after the unlock, as the lock screen names nothing from the vaults (the warning may name files).
                    val imported = t("Plaintext imported {n} items before it locked.", "n" to r.items.toLong())
                    warn(if (r.incomplete) "$imported ${t("Some of it may not have reached the server. Check your items before importing that file again, and keep the file until then.")}" else imported)
                }
                lockedSince -> warn(t("Plaintext locked during the import, so some of it may be missing. Check your items before importing that file again, and keep the file until then."))
                r != null && shown -> run.result = r
                r != null -> {
                    flash(t("Imported {n} items.", "n" to r.items.toLong()))
                    r.warning?.let { warn(t(it)) }
                }
                shown -> run.failed = failed?.let(::errorText) ?: ""
                else -> failed?.let { show(it) }
            }
        }
    }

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
        throw UserError(t("That Secret Key belongs to {name}, which is already on this phone. Unlock Plaintext first, then add it again from Settings.", "name" to k.name))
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
            warn(t("This phone couldn't store the Secret Key of {name}, so it's kept only until Plaintext stops running. Save its Emergency Kit now: you'll need it to sign in here again.", "name" to k.name))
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
        if (!mayAdd()) throw UserError(t("Plaintext locked. Unlock it first, then add the account."))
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
                    if (epoch != e && (locked || mark)) { cancelKeyStep(); throw UserError(t("Plaintext locked meanwhile. Sign in again.")) }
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
                if (vault.secretKeyUnstored(id)) t("{name} was added. Save its Emergency Kit from Settings → {username} now.", "name" to it.name, "username" to it.username)
                else t("{name} was added. Save its Emergency Kit from Settings → {username}.", "name" to it.name, "username" to it.username)
            )
        }
    }

    /** Nothing on this device can resume a session without the password. */
    private val sessionsStored get() = vault.unlockWith != 0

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
            warn(
                if (vault.screenLock) t("This phone couldn't set up unlocking with your screen lock, so use your password for now. Try turning it off and on again in Settings → Security.")
                else t("This phone couldn't set up unlocking with your {name}, so use your password for now. Try turning it off and on again in Settings → Security.", "name" to Vault.biometricName(context)),
            )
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

    /**
     * What unlocks changed in Settings, which shows it as [BIOMETRICS] work: the key says what opens it for good, so a new
     * one, with every open account's session stored again. A locked account's goes until its password unlocks it.
     */
    fun unlockChanged(biometrics: Boolean = vault.biometrics, screenLock: Boolean = vault.screenLock) = act(BIOMETRICS) {
        if (restricted) return@act
        withContext(keystore) {
            vault.biometrics = biometrics
            vault.screenLock = screenLock
            vault.forgetAllSessions()
        }
        if (!sessionsStored) return@act
        for (id in accounts.map { it.id }) runCatching { call { it.unlockData(id) } }.onSuccess { saveSession(id, it).join() }
    }

    private fun setUpAgain() =
        if (vault.screenLock) t("Unlocking without your password had to be set up again. Enter your password once to turn it back on.")
        else t("Unlocking with your {name} had to be set up again. Enter your password once to turn it back on.", "name" to Vault.biometricName(context))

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
                        // With the screen lock allowed, only the phone's screen lock going away ends the key.
                        say(if (vault.screenLock) setUpAgain() else t("Your fingerprints or face changed, so enter your password once to turn biometric unlock back on."))
                    } else if (x is BioKeyException && withContext(keystore) { vault.bioKeyFailed() }) {
                        say(setUpAgain())
                    } else {
                        say(if (vault.screenLock) t("Couldn't open your vaults. Try again, or use your password.") else t("Couldn't open your vaults with your {name}. Try again, or use your password.", "name" to Vault.biometricName(context)))
                    }
                    unlocking = false
                    return@launch
                }
                // Stored sessions, but none opened: their key is gone, so they never will.
                if (sessions.isEmpty()) {
                    withContext(keystore) { vault.forgetAllSessions() }
                    say(setUpAgain())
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
                        errors += t("{name} was signed out. Enter its password to sign in again.", "name" to k.name)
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
        } ?: throw UserError(t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."))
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
        RatingPrompt.used(context)
        if (inboxNext) { inboxNext = false; tab = Tab.Inbox }
        touch()
        reload()
        // Kept until its account opens.
        heldWarnings.filter { account(it.first) != null }.forEach { heldWarnings -= it; warn(it.second) }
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
                pollApprovals()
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
        rateTurn = 0 // the rating dialog never greets a return
        // A save from Autofill left unfinished: its password doesn't stay in memory. Not while the unlock waits on the browser (security key).
        if (!external) autofillSave = null
        val off = screenOff()
        if ((vault.autoLockMinutes == 0 && !external) || off) lock(keepClipboard = leavingToPaste && !off)
        leavingToPaste = false
    }
    fun foregrounded() {
        leavingToPaste = false
        // Another screen than the one a hand-off waits for (the app itself, say): lock first.
        if (handoff != null) dropHandOff()
        external = false
        // Perhaps somewhere else by now, or with the permission given in the system's settings.
        // Not after a no: the system would put its question up again unasked.
        if (filter == Filter.Nearby && (fix != Fix.Denied || mayLocate(context))) nearTurn++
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
        if (vault.autoLockMinutes == Vault.ON_DEVICE_LOCK) return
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

    fun lock(keepClipboard: Boolean = false) {
        // Before the return below: already locked by a lock that kept the copy, any other lock clears it.
        if (!keepClipboard) Clipboard.clear(context)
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
        noteAutofillKinds()
        // Without a stored session the next unlock signs in again, so end these.
        core.lock(!sessionsStored)
        clearScreen()
    }

    /** What a lock leaves on screen: nothing open, nothing shown. */
    private fun clearScreen() {
        autofillSave = null
        rateTurn = 0
        reviewing = null
        leaving = null
        purging = null
        if (banner == bannerUnsent?.text || banner == bannerLeave?.text) banner = null
        bannerUnsent = null
        bannerLeave = null
        idleJob?.cancel()
        accounts = emptyList(); items = emptyList(); vaults = emptyList(); watch = emptyList(); dismissed = emptyList(); duplicates = emptyList(); reused = emptyList(); watchAt = null; breachCounted = false; sitesKnown = false; kinds = emptyList(); tags = emptyList()
        inbox = emptyMap(); breached = emptyMap(); agents = emptyMap(); verifiedAgents = emptySet()
        approvals = emptyMap()
        Approvals.clear(context)
        inboxNext = false
        stack.clear()
        // What a file holds (its vaults' names) goes; an import still running carries on.
        imports.reset("")
        tab = Tab.Items
        filter = Filter.All
        leaveNearby()
        hasPlaces = false
        endSelection()
        moving = null
        query = ""
        wipeCache()
        icons.clear()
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
            Clipboard.clear(context)
            RatingPrompt.forget(context)
            clearScreen()
        }
        withContext(Dispatchers.IO) {
            if (!deleted) core.signOut(id, server, stored, replaced)
            stored?.accountKey?.fill(0)
        }
        inbox = inbox - id
        agents = agents - id
        setApprovals(id, emptyList())
        approvals = approvals - id
        heldWarnings.removeAll { it.first == id }
        wipeCache()
        // Locked (the lock screen, or the last account gone): the lists stay empty.
        if (locked) return@launch
        reload()
        if (known.isNotEmpty() && accounts.isEmpty()) lock()
    }

    /** Settings' "Website icons": off deletes every account's icons fetched so far and asks no site again. */
    fun useSiteIcons(on: Boolean) {
        // Rust first: off deletes the icons kept even if saving the setting fails.
        core.setSiteIcons(on)
        vault.siteIcons = on
        siteIcons = on
        icons.clear()
    }

    // ----- Data -----

    /**
     * What Autofill may fill while locked ([Vault.autofillKinds]), as it is now: on each reload (an edit, a sync) and
     * at the lock. With an account still locked, whose cards it can't see, it only adds to what was known.
     */
    fun noteAutofillKinds() {
        if (locked) return
        val now = setOf("card", "identity").filter { core.autofillProfiles(it).isNotEmpty() }.toSet()
        vault.autofillKinds = if (lockedAccounts.isEmpty()) now else vault.autofillKinds?.let { it + now } ?: return
    }

    /** Re-read lists from Rust's in-memory copies: cheap, no network. */
    fun reload() {
        accounts = core.accounts()
        noteAutofillKinds()
        // The dialog describes the warning it opened on: one that now reads differently
        // (no longer shared, say) or is gone needs a new review.
        reviewing?.let { r -> if (warning(r.account, r.vault) != r.warning) reviewing = null }
        vaults = core.vaults()
        core.watchtower().let { watch = it.items; dismissed = it.dismissed; duplicates = it.duplicates; reused = it.reused; sitesKnown = it.sitesKnown }
        val every = core.items(null, null, "", false)
        ownIcons = every.filter { it.icon.isNotEmpty() && ownKind(it.kind) != null }.associate { it.kind to it.icon }
        val (k, tg) = kindsAndTags(every.map { it.kind to it.tags }, itemKinds().map { it.id })
        kinds = k
        tags = tg
        hasPlaces = every.any { it.placed }
        // The last item of a kind or with a tag gone, a vault left or its account signed out of: back to every item.
        when (val f = filter) {
            is Filter.Vault -> if (vault(f.account, f.id) == null) filter = Filter.All
            is Filter.Kind -> if (k.none { it.first == f.id }) filter = Filter.All
            is Filter.Tag -> if (tg.none { it.first == f.name }) filter = Filter.All
            Filter.Nearby -> if (!hasPlaces) filter = Filter.All
            else -> {}
        }
        val found = items.isNotEmpty()
        requery(every)
        // The last item a search found is gone (deleted, archived, moved): so is the search, or the list stays empty.
        if (found && items.isEmpty() && query.isNotEmpty()) { query = ""; requery(every) }
    }

    /** Re-read the list alone, for the search typed: nothing else [reload] reads changes with it. [every]: every item
     *  outside Archive, when [reload] has just read it. */
    fun requery(every: List<ItemSummary>? = null) {
        val all = { archived: Boolean -> if (!archived && every != null && query.isEmpty()) every else core.items(null, null, query, archived) }
        if (filter != Filter.Nearby) leaveNearby()
        var list = when (val f = filter) {
            is Filter.Vault -> core.items(f.account, f.id, query, false)
            Filter.Archive -> all(true)
            Filter.Trash -> core.trashedItems(query)
            Filter.Favorites -> all(false).filter { it.favorite }
            Filter.Nearby -> nearby()
            Filter.All -> all(false)
            is Filter.Kind -> all(false).filter { it.kind == f.id }
            is Filter.Tag -> all(false).filter { f.name in it.tags }
        }
        if (vault.sortRecent && filter != Filter.Trash && filter != Filter.Nearby) list = list.sortedByDescending { it.updated }
        items = list
        // Picked items the list no longer shows (deleted, moved, not matching the search) aren't acted on.
        if (picked.isNotEmpty()) list.mapTo(HashSet()) { it.ref }.let { shown -> picked = picked.filterTo(HashSet()) { it in shown } }
        // A search key changes no item: an open one (a tablet's, beside the list) isn't read again.
        if (every != null) version++
    }

    /** Find where this phone is, once, for Nearby. What was near last time stays until there's an answer. */
    fun lookNearby() {
        looking?.cancel()
        fix = Fix.Looking
        looking = scope.launch {
            val p = whereAmI(context)
            if (locked || filter != Filter.Nearby) return@launch
            here = p
            fix = if (p == null) Fix.Failed else Fix.Found
            requery()
        }
    }

    fun nearbyDenied() {
        forgetPosition()
        fix = Fix.Denied
        requery()
    }

    /** The list closed: where this phone was goes with it, and the next time it opens it looks. */
    private fun leaveNearby() {
        forgetPosition()
        nearTurn = nearLooked + 1
    }

    private fun forgetPosition() {
        looking?.cancel()
        looking = null
        here = null
        distances = emptyMap()
        fix = Fix.Looking
    }

    private fun nearby(): List<ItemSummary> {
        val near = here?.let { core.nearby(it.lat, it.lon, it.accuracy, query) }.orEmpty()
        distances = near.associate { it.item.ref to it.meters }
        return near.map { it.item }
    }

    /** Show [f] in the list, out of a selection of many. */
    fun choose(f: Filter) {
        filter = f
        items = emptyList() // another list may have none of what the search found: it stays, for the next one
        endSelection()
        // A chip's list: reading everything again (Watchtower too) takes far longer than the list, and changes nothing.
        if (f == Filter.All || f is Filter.Kind) requery() else reload()
    }

    fun endSelection() {
        selecting = false
        picked = emptySet()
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
                        Triple(id, null, runCatching { core.inbox(id) to runCatching { core.approvals(id) }.getOrNull() }.getOrNull())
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
            for ((id, err, read) in results) {
                val (entries, waiting) = read ?: (null to null)
                // Not one signed out here meanwhile: that needs no word. One the server signed out is still known.
                if (known(id) == null) continue
                if (accounts.any { it.id == id }) {
                    if (entries != null) box[id] = entries.filter { it.id !in droppedInbox }
                    if (waiting != null && !locked && epoch == e) setApprovals(id, waiting.filter { it.id !in droppedInbox })
                }
                // The server signed it out: its waiting sessions go, with their notifications, as signOut does.
                if (err is PlaintextException.SignedOut && epoch == e) {
                    setApprovals(id, emptyList())
                    approvals = approvals - id
                    box.remove(id)
                    agents = agents - id
                }
                when (err) {
                    null, is PlaintextException.Locked -> {}
                    is PlaintextException.Network -> if (asked) first = first ?: err
                    // Named: a biometric unlock opens every account before this sync finds which one was signed out.
                    is PlaintextException.SignedOut -> first = first ?: known(id)?.let { UserError(t("{name} was signed out. Enter its password to sign in again.", "name" to it.name)) } ?: err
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
    fun problemText(p: String) = t(p.substringBefore(" (plaintext ").replaceFirstChar { it.uppercase() })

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
                flash(r.check.name?.let { if (r.deletes) t("Deleted {name}", "name" to vaultName(it)) else t("Left {name}", "name" to vaultName(it)) } ?: t("Left the vault"))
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
                flash(if (n == 0) t("Nothing was left to drop") else t("Dropped {n} unsent changes", "n" to n))
            } catch (x: Exception) {
                if (epoch != e) return@track
                reload()
                show(x)
            }
        }
    }

    /** What the Inbox's badge counts: entries that can be acted on (an unreadable one has no id) and waiting sessions. */
    val inboxCount get() = inbox.values.sumOf { l -> l.count { it.id.isNotEmpty() } } + approvals.values.sumOf { it.size }

    /** The Inbox asked to post notifications in this run (Android 13 and later): not again until the next. */
    var askedToNotify = false

    /** Sessions answered or found gone here, counted: a [pollApprovals] read from before one is dropped. */
    private var answers = 0

    /** An approval's notification was tapped while locked: the Inbox opens with the next unlock. */
    var inboxNext = false

    /** When [pollApprovals] last asked ([android.os.SystemClock.elapsedRealtime]). */
    private var approvalsRead = 0L

    /**
     * An agent's session waits for its owner, who may be in another app (a terminal running it, say): read the
     * waiting sessions about every 30 seconds while unlocked, one small request per account. The app locks when the
     * screen goes off, so that's all the time there is to ask.
     */
    fun pollApprovals() {
        val now = android.os.SystemClock.elapsedRealtime()
        if (locked || now - approvalsRead < 30_000) return
        approvalsRead = now
        val (e, ids, n) = Triple(epoch, accounts.map { it.id }, answers)
        scope.launch {
            val read = ids.map { id -> id to withContext(Dispatchers.IO) { runCatching { core.approvals(id) }.getOrNull() } }
            // Answered meanwhile: read before the answer, it could bring the session back (a sync may have
            // forgotten [droppedInbox] since).
            if (epoch != e || locked || answers != n) return@launch
            for ((id, l) in read) if (l != null && accounts.any { it.id == id }) setApprovals(id, l.filter { it.id !in droppedInbox })
        }
    }

    /** An account's waiting sessions as just read: a new one is also a notification, one gone is taken away. */
    private fun setApprovals(account: String, now: List<AgentApproval>) {
        val was = approvals[account].orEmpty()
        if (was == now) return
        approvals = approvals + (account to now)
        now.filter { a -> was.none { it.id == a.id } }.forEach { Approvals.post(context, it) }
        was.filter { w -> now.none { it.id == w.id } }.forEach { Approvals.withdraw(context, it.id) }
    }

    /** A session answered here ([answered]) or found gone: off the Inbox now, not after the next read. One gone may
     *  come back, as the same request, while the agent still asks. */
    fun dropApproval(account: String, id: String, answered: Boolean) {
        answers++
        if (answered) droppedInbox += id
        setApprovals(account, approvals[account].orEmpty().filter { it.id != id })
    }

    /** Your agents this device has verified, as "account/name" ([loadAgents]): only those can be given a vault. */
    var verifiedAgents by mutableStateOf(setOf<String>())

    /** Read every account's agents again; one that fails keeps what it showed, and says why unless [quiet]. */
    suspend fun loadAgents(quiet: Boolean = false) {
        val e = epoch
        // Off the main thread: these wait for the account, which a sync or another read may hold for a while.
        val read = accounts.associate { a -> a.id to runCatching { call { it.agents(a.id) } } }
        if (epoch != e) return
        agents = read.mapValues { (id, r) -> r.getOrElse { agents[id].orEmpty() } }
        // Also when the read failed: verifying is local, so offline it shows at once all the same.
        val all = agents
        verifiedAgents = call { c -> all.flatMap { (id, l) -> l.filter { c.isVerified(id, it.name) }.map { "$id/${it.name}" } }.toSet() }
        if (!quiet) read.values.firstNotNullOfOrNull { it.exceptionOrNull() }?.let { show(it) }
    }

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

    fun newItem(kind: String) = newItem(itemTemplate(kind))

    /** [data]: a new item, empty, of a kind or from someone's template. */
    fun newItem(data: ItemData) {
        val (a, v) = newItemTarget() ?: run { say(t("There's no vault you can add items to yet.")); return }
        if (data.kind == "login" || data.kind == "password") data.password = generateFor(context, GenScope.Item, prefill = true)
        push(Route.Edit(a, v, null, data))
    }

    /** *New template*, or *Save as template* with an item's fields ([data]): in [at], or where new items go. */
    fun newTemplate(data: TemplateData, at: Pair<String, String>? = null) {
        push(Route.Template(at ?: newItemTarget() ?: run { say(t("There's no vault you can add items to yet.")); return }, data, fresh = true))
    }

    /** Send a template saved or deleted on this phone. Offline it waits for the next sync; a refusal is on the banner. */
    fun pushTemplates(account: String, vault: String) {
        val e = epoch
        act {
            try {
                call { it.pushVault(account, vault) }
                if (epoch == e) reload()
            } catch (x: Exception) { if (epoch == e) show(x) }
        }
    }

    fun deleteTemplate(o: OwnTemplate) = act("template/${o.t.id}") {
        call { it.deleteTemplate(o.vault.accountId, o.vault.id, o.t.id) }
        reload()
        pushTemplates(o.vault.accountId, o.vault.id)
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
        val (login, sibling) = saveInto(s, same, { it.second.urls }, { it.second.password }) ?: return flash(t("Already saved in Plaintext"))
        login?.let { (i, d) ->
            d.password = s.password
            if (sibling) d.urls = d.urls + s.target
            push(Route.Edit(i.accountId, i.vaultId, i.id, d, fresh = true))
            return
        }
        val (a, v) = newItemTarget() ?: return say(t("There's no vault you can add items to yet."))
        push(Route.Edit(a, v, null, itemTemplate("login").apply { title = s.title; username = s.username; password = s.password; urls = listOf(s.target) }, fresh = true))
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
        flash(t("Moved {title} to Recently Deleted", "title" to title.ifEmpty { t("Untitled") })) { restore(ref) }
    }

    /** Dismiss a Watchtower finding on an item ([ids]: a group of copies in its vault), on every device, with Undo on the
     *  toast; or show it again (UI.md "Watchtower" → Dismissing). Saved with the item, without a new version. */
    fun dismiss(finding: Finding, ref: ItemRef, title: String, dismissed: Boolean, ids: List<String> = listOf(ref.item)): Unit = act("dismiss/${ref.key}/$finding") {
        val e = epoch
        call { it.setDismissed(ref.account, ref.vault, ids, finding, dismissed) }
        // Locked meanwhile: nothing to show.
        if (epoch != e) return@act
        reload()
        val name = title.ifEmpty { t("Untitled") }
        if (dismissed) flash(if (finding == Finding.NO_TWO_FACTOR) t("Stopped suggesting two-factor for {title}", "title" to name) else t("Dismissed for {title}", "title" to name)) { dismiss(finding, ref, title, false, ids) }
    }

    fun canEdit(account: String, vault: String) = vault(account, vault)?.role.let { it != null && it != Role.READER }

    /** What merging [refs] (a group of copies, or the selection) would do, to ask which one to keep; null when there
     *  aren't two of them here any more. */
    fun mergePreview(refs: List<ItemRef>): MergePreview? = core.mergePreview(refs.map(::key)).takeIf { it.rows.size > 1 }

    /** Why the selection can't be merged into one item, if it can't. */
    fun mergeOff(refs: Set<ItemRef>): String? {
        refs.firstOrNull { !canEdit(it.account, it.vault) }?.let { r ->
            return t("You can only view {vault}, so its items can’t be merged.", "vault" to vaultName(vault(r.account, r.vault)?.name.orEmpty()))
        }
        val kinds = items.filter { it.ref in refs }.mapTo(HashSet()) { it.kind }
        return if (kinds.size > 1) t("Only items of the same type can be merged.") else null
    }

    /** Make one item of several: [keep] gets everything the others have that it doesn't, and they go to Recently
     *  Deleted. With [opens] it's then the one open, beside the list. */
    fun merge(others: List<ItemSummary>, keep: ItemSummary, opens: Boolean) = act(MERGING) {
        val e = epoch
        val results = call { it.mergeBatch(key(keep.ref), others.map { o -> key(o.ref) }) }
        // Locked meanwhile: nothing to show.
        if (epoch != e) return@act
        if (keep.ref in picked) {
            endSelection()
            // Not over an editor opened meanwhile, whose draft would go with it.
            if (opens && !linkWaits) open(Route.Item(keep.ref))
        }
        val gone = others.zip(results).filter { it.second.error == null }.map { it.first.ref }
        stack.removeAll { it is Route.Item && it.ref in gone }
        reload()
        fun title(i: ItemSummary) = i.title.ifEmpty { t("Untitled") }
        val stayed = others.zip(results).mapNotNull { (o, r) -> r.error?.let { t("{title}: {error}", "title" to title(o), "error" to t(it)) } }
        if (stayed.isEmpty()) flash(t("Merged into {title}", "title" to title(keep)))
        else say(t("Merged into {title}, but {n} items stayed where they were: {failures}", "title" to title(keep), "n" to stayed.size, "failures" to stayed.joinToString("; ")))
    }

    /** Delete the selection at once (`trash_batch`: one pull and one push per vault), with one Undo for all of them. */
    fun deleteMany(refs: List<ItemRef>) = act("items-delete") {
        val e = epoch
        val results = call { it.trashBatch(refs.map(::key), true) }
        // Locked meanwhile: nothing to show.
        if (epoch != e) return@act
        endSelection()
        val done = refs.zip(results).filter { it.second.error == null }.map { it.first }
        stack.removeAll { it is Route.Item && it.ref in done }
        reload()
        results.firstNotNullOfOrNull { it.error }?.let { say(t("{n} items couldn't be deleted: {error}", "n" to refs.size - done.size, "error" to t(it))) }
        if (done.isNotEmpty()) flash(t("Moved {n} items to Recently Deleted", "n" to done.size)) {
            act("items-restore") {
                // All in one go; the first failure goes on the banner.
                val back = call { it.trashBatch(done.map(::key), false) }
                reload()
                back.firstNotNullOfOrNull { it.error }?.let { say(t(it)) }
            }
        }
    }

    /**
     * Move the selection to [to] at once (`move_batch`: a few requests however many, each one's attachments re-encrypted
     * for the new vault), with its progress in [moving]. Ones already there are skipped, ones in a vault you can only view
     * fail, and the ones that fail are listed while the rest stay moved. One batch at a time.
     */
    fun moveMany(refs: List<ItemRef>, to: VaultInfo) {
        // (The picks gone meanwhile: a sync removed them.)
        if (refs.isEmpty()) return
        if (MOVING in running) return flash(t("Still moving the last items"))
        val name = vaultName(to.name)
        val titles = items.associate { it.ref to it.title.ifEmpty { t("Untitled") } }
        fun title(r: ItemRef) = titles[r] ?: t("Untitled")
        var skipped = 0
        val failed = mutableListOf<String>()
        val work = mutableListOf<ItemRef>()
        for (r in refs) when {
            // The vault itself, through whichever of your accounts it's shared with.
            r.vault == to.id -> skipped++
            vault(r.account, r.vault)?.role.let { it == null || it == Role.READER } -> failed += t("{title}: you can only view its vault.", "title" to title(r))
            else -> work += r
        }
        val m = Moving(name, work.size)
        moving = m
        val e = epoch
        act(MOVING) {
            // Whatever happens, a dialog left showing progress goes.
            try {
                // Told on the move's thread: handed to the main one, never throwing.
                val listener = object : MoveListener { override fun step(step: MoveStep) { scope.launch { m.step = step } } }
                val results = try {
                    if (work.isEmpty()) emptyList() else call { it.moveBatch(work.map(::key), to.accountId, to.id, listener) }
                } catch (x: Exception) {
                    if (epoch != e) return@act
                    throw x
                }
                var (moved, cut) = 0 to 0
                val gone = mutableSetOf<ItemRef>()
                for ((r, res) in work.zip(results)) {
                    val error = res.error
                    if (error == null) { moved++; gone += r; continue }
                    if (res.locked) cut++
                    failed += t("{title}: {error}", "title" to title(r), "error" to t(error))
                }
                // Locked meanwhile: said after the unlock. The ones it had already copied finish moving with the unlock's sync.
                if (epoch != e) {
                    if ((moved > 0 || cut > 0) && known(to.accountId) != null) {
                        val said = t("Plaintext locked while moving {n} items to {name}, with {moved} moved. Any it had already copied there finish moving now; the rest stayed where they were.", "n" to refs.size, "name" to name, "moved" to moved)
                        if (locked || account(to.accountId) == null) hold(to.accountId, said) else { reload(); warn(said) }
                    }
                    return@act
                }
                // Not a selection started meanwhile (Close leaves the move running).
                if (picked.isEmpty() || picked.any { it in refs }) endSelection()
                stack.removeAll { it is Route.Item && it.ref in gone }
                reload()
                if (!m.shown) {
                    // Closed meanwhile: said where it can be seen.
                    if (moved > 0) flash(t("Moved {n} items to {name}", "n" to moved, "name" to name))
                    if (failed.isNotEmpty()) say(t("{n} items couldn't be moved to {name}: {failures}", "n" to failed.size, "name" to name, "failures" to failed.joinToString("; ")))
                    return@act
                }
                // Whole sentences, one after another.
                m.result = listOfNotNull(
                    if (moved == 0 && failed.isEmpty()) t("They were all in {name} already.", "name" to name) else t("Moved {n} items to {name}.", "n" to moved, "name" to name),
                    if (skipped > 0 && (moved > 0 || failed.isNotEmpty())) t("{n} items were already there.", "n" to skipped) else null,
                    if (failed.isNotEmpty()) t("{n} items couldn't be moved:", "n" to failed.size) else null,
                ).joinToString(" ")
                m.failures = failed
            } finally {
                if (moving == m && m.result == null) moving = null
            }
        }
    }

    /**
     * Rename a tag (or take it off, [to] null) on every item that has it, archived ones too, in every account and vault
     * you can edit (`retag`). The list showing the tag follows it to its new name.
     */
    fun retag(from: String, to: String?) = act("retag") {
        val e = epoch
        val target = to?.trim()
        val r = try { call { it.retag(from, target) } } catch (x: Exception) {
            // Locked meanwhile: nothing shows over the lock screen. Otherwise some vaults may have changed before the error.
            if (epoch != e) return@act
            reload()
            throw x
        }
        if (epoch != e) return@act
        // (Not when nothing changed: the old name is still there.)
        if (target != null && r.items > 0u && filter == Filter.Tag(from)) filter = Filter.Tag(target)
        reload()
        if (r.items > 0u) flash(if (target != null) t("Renamed the tag on {n} items", "n" to r.items.toInt()) else t("Took the tag off {n} items", "n" to r.items.toInt()))
        fun names(l: List<String>) = l.joinToString(", ") { vaultName(it) }
        // One banner for both, so neither hides the other.
        val said = listOfNotNull(
            if (r.failed.isNotEmpty()) t("The tag changed on this device, but {vaults} didn't take it yet. The next sync tries again.", "vaults" to names(r.failed)) else null,
            if (r.skipped.isNotEmpty()) t("You can only view {vaults}, so the items there keep the tag.", "vaults" to names(r.skipped)) else null,
        )
        if (said.isNotEmpty()) say(said.joinToString(" "))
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
            "username" -> if (d.username.isNotEmpty()) copyValue(d.username, t("Username"), sensitive = false)
            "totp" -> {
                val c = totpCode(d.totp)
                if (c != null) copyValue(c.code, t("One-time code")) else if (d.totp.isNotEmpty()) flash(t("That one-time code setting isn’t valid."))
            }
            else -> if (d.password.isNotEmpty()) copyValue(d.password, t("Password"))
        }
    }

    /** The breach check was turned off: nothing more is said of breached passwords or sites. */
    fun forgetBreaches() {
        breached = emptyMap()
        breachCounted = false
        core.forgetBreachedSites()
        if (!locked) reload()
    }

    /** Only the first five characters of each password's SHA-1 leave the device, and the list of breached sites comes
     *  whole. */
    suspend fun runBreachCheck() {
        val e = epoch
        // Not locked meanwhile (the items after a lock are skipped, so the count would be short), nor turned off.
        val on = { epoch == e && vault.breachCheck }
        val unreachable = { UserError(t("Couldn’t reach Have I Been Pwned, so the breach check didn’t finish. Check your connection and try again.")) }
        breachCounted = false
        val found = mutableMapOf<String, ULong>()
        val seen = mutableMapOf<String, ULong>()
        for (s in withContext(Dispatchers.IO) { core.breachItems() }) {
            if (!on()) return
            // Read now, not when listed: one that has become the account password meanwhile is skipped too.
            val pw = withContext(Dispatchers.IO) { core.breachPassword(s.accountId, s.vaultId, s.id) } ?: continue
            // Stops at the first failed lookup: offline, each of the rest would wait out its own timeout.
            val n = seen[pw] ?: try {
                withContext(Dispatchers.IO) { breachCount(pw) }
            } catch (_: PlaintextException.Network) {
                throw unreachable()
            }.also { seen[pw] = it }
            if (n > 0u) found[s.ref.key] = n
        }
        if (!on()) return
        breached = found
        breachCounted = true
        // Last, so the passwords are checked without it too.
        try { withContext(Dispatchers.IO) { core.loadBreachedSites() } } catch (_: PlaintextException.Network) { throw unreachable() }
        if (epoch == e) reload()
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
        /** The [running] key of a move of many. */
        const val MOVING = "items-move"
        const val MERGING = "items-merge"

        private fun key(r: ItemRef) = ItemKey(r.account, r.vault, r.item)

        /**
         * The vault menu's kinds and tags, from each item's kind and tags (those outside Archive), each with how many:
         * kinds in [order] (the core's `item_kinds`, a newer one last), tags by name whatever their case.
         */
        fun kindsAndTags(items: List<Pair<String, List<String>>>, order: List<String>): Pair<List<Pair<String, Int>>, List<Pair<String, Int>>> {
            val kinds = linkedMapOf<String, Int>()
            val tags = mutableMapOf<String, Int>()
            for ((kind, its) in items) {
                kinds[kind] = (kinds[kind] ?: 0) + 1
                for (t in its) tags[t] = (tags[t] ?: 0) + 1
            }
            val at = { k: String -> order.indexOf(k).let { if (it < 0) Int.MAX_VALUE else it } }
            return kinds.toList().sortedBy { at(it.first) } to tags.toList().sortedWith(compareBy({ it.first.lowercase() }, { it.first }))
        }

        fun deviceName(c: Context): String =
            Settings.Global.getString(c.contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL
    }
}
