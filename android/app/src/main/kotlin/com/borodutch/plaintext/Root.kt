package com.borodutch.plaintext

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.width
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.NavigationRailItemDefaults
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Feedback
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.Inbox
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.key
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key as KeyCode
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import uniffi.plaintext_ffi.MoveStep
import uniffi.plaintext_ffi.UnsentChanges

@Composable
fun Root() {
    val model = LocalContext.current.model
    LaunchedEffect(model.locked, model.autofillSave, model.version) { model.openAutofillSave() }
    LaunchedEffect(model.link, model.locked, model.onboarding, model.linkWaits) { model.followLink() }
    // Google Play's rating dialog, once the toast of a copy or save is gone and nothing came over the items.
    val activity = LocalActivity.current
    LaunchedEffect(model.rateTurn) {
        if (model.rateTurn == 0) return@LaunchedEffect
        delay(3_000)
        activity?.let(model::askToRate)
    }
    Box(Modifier.fillMaxSize().background(P.bg)) {
        when {
            model.known.isEmpty() || model.onboarding -> Onboarding()
            model.locked -> UnlockScreen()
            else -> Main()
        }
        // Work a tap started (a delete, a share) is on its way: some calls wait on a slow server.
        if (model.running.isNotEmpty() && !model.locked) {
            LinearProgressIndicator(Modifier.fillMaxWidth().statusBarsPadding(), color = P.accent, trackColor = Color.Transparent)
        }
        Banner()
        LeaveDialog()
        PurgeDialog()
        if (!model.locked) MovingDialog()
        if (!model.locked && !model.onboarding) NoticeDialog()
        ToastBar()
    }
}

/** Wide windows (tablets, unfolded foldables, phones on their side, split screen) get a rail and two panes. */
private const val WIDE_DP = 600
/** The editor opens in a dialog when the window has room for one; otherwise it takes the window, as on a phone. */
private const val DIALOG_HEIGHT_DP = 480
/** Whether the window is wide enough for the panes, for screens that act on it (the editor, after a save). */
val LocalWide = compositionLocalOf { false }

/** What a wide window draws: the screen in the detail pane, and the editor in a dialog over it. */
private fun panes(stack: List<Route>, dialog: Boolean): Pair<Route?, Route?> {
    val edit = stack.lastOrNull()?.takeIf { dialog && it.isEditor } ?: return stack.lastOrNull() to null
    // An editor under this one (an Autofill save landed while editing) waits for it, out of sight.
    return stack.lastOrNull { !it.isEditor } to edit
}

@Composable
private fun Main() {
    val model = LocalContext.current.model
    val top = model.stack.lastOrNull()
    BackHandler(enabled = top != null || model.tab != Tab.Items) {
        if (top != null) model.pop() else model.tab = Tab.Items
    }
    // Each tab keeps its place in its list while a page covers it on a phone, or another tab shows. A lock takes this too.
    val places = rememberSaveableStateHolder()
    // The window's size, not the screen's: split screen and freeform windows count.
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= WIDE_DP.dp
        val (page, dialog) = panes(model.stack, wide && maxHeight >= DIALOG_HEIGHT_DP.dp)
        // One pane at a time: a phone, an editor on a window too short for a dialog, or adding an account (its
        // steps hold the window until the server answers, and the rail would let you leave halfway).
        val single = !wide || page?.isEditor == true || page == Route.AddAccount
        val listWidth = ((maxWidth - 80.dp) * 0.4f).coerceIn(260.dp, 400.dp)
        // The panes keep their places in both layouts, so what a screen remembers survives a rotation or a fold.
        Row(Modifier.fillMaxSize()) {
            if (!single) Rail()
            if (!single || page == null) {
                val list = if (single) Modifier.weight(1f) else Modifier.width(listWidth)
                // Beside the rail and the detail pane, the window's side insets (a cutout, side nav buttons) are theirs.
                val sides = if (single) Modifier else Modifier.consumeWindowInsets(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
                Box(list.fillMaxHeight().then(sides)) { CompositionLocalProvider(LocalWide provides wide) { Tabs(places, bar = single) } }
            }
            if (!single) VerticalDivider(color = P.surface)
            if (!single || page != null) {
                val sides = if (single) Modifier else Modifier.consumeWindowInsets(WindowInsets.safeDrawing.only(WindowInsetsSides.Start))
                Box(Modifier.weight(1f).fillMaxHeight().then(sides)) {
                    // Keyed, so the next item or account opened here starts afresh rather than with this one's state.
                    if (page != null) key(page) { CompositionLocalProvider(LocalWide provides wide) { Page(page) } } else Placeholder()
                }
            }
        }
        if (dialog != null) {
            // The dialog takes the window's insets itself, so it shrinks above the keyboard (keeping Save in sight)
            // rather than sliding up under it.
            Dialog(onDismissRequest = {}, properties = DialogProperties(usePlatformDefaultWidth = false, dismissOnClickOutside = false, dismissOnBackPress = false, decorFitsSystemWindows = false)) {
                // Input here goes to the dialog's window, never the activity's, so it's counted for auto-lock here.
                val active = Modifier
                    .pointerInput(Unit) { awaitPointerEventScope { while (true) { awaitPointerEvent(PointerEventPass.Initial); model.touch() } } }
                    .onPreviewKeyEvent { model.touch(); false }
                Box(Modifier.fillMaxSize().safeDrawingPadding().then(active), contentAlignment = Alignment.Center) {
                    Box(Modifier.widthIn(max = 640.dp).fillMaxWidth(0.9f).fillMaxHeight(0.94f).clip(RoundedCornerShape(16.dp))) {
                        key(dialog) { CompositionLocalProvider(LocalWide provides wide) { Page(dialog) } }
                    }
                }
            }
        }
    }
}

@Composable
private fun Page(top: Route) {
    val model = LocalContext.current.model
    when (top) {
        is Route.Item -> ItemDetail(top.ref)
        is Route.Edit -> ItemEditor(top)
        is Route.Template -> TemplateEditor(top)
        Route.Vaults -> VaultsScreen()
        is Route.Vault -> VaultScreen(top.account, top.id)
        is Route.Activity -> ActivityScreen(top.account, top.vault)
        is Route.Verify -> VerifyScreen(top.account, top.username)
        Route.Agents -> AgentsScreen()
        is Route.Agent -> AgentScreen(top)
        Route.Import -> ImportScreen()
        Route.Export -> ExportScreen()
        is Route.AddDevice -> AddDeviceScreen(top.account)
        is Route.Account -> AccountScreen(top.account)
        Route.Security -> SecurityScreen()
        Route.AddAccount -> Onboarding(adding = true, onClose = { model.pop() })
        is Route.People -> PeopleScreen(top)
        is Route.Person -> PersonScreen(top)
        is Route.Links -> LinksScreen(top.account)
        is Route.Code -> CodeScreen(top.link)
    }
}

private val tabs get() = listOf(Tab.Items to t("Items"), Tab.Watchtower to t("Watchtower"), Tab.Inbox to t("Inbox"), Tab.Settings to t("Settings"))

@Composable
private fun TabIcon(t: Tab) {
    val model = LocalContext.current.model
    when (t) {
        Tab.Items -> Icon(Icons.Rounded.Key, null)
        Tab.Watchtower -> BadgedBox(badge = { if (model.watch.isNotEmpty()) Badge { Text("${model.watch.size}") } }) { Icon(Icons.Rounded.Visibility, null) }
        Tab.Inbox -> BadgedBox(badge = { if (model.inboxCount > 0) Badge { Text("${model.inboxCount}") } }) { Icon(Icons.Rounded.Inbox, null) }
        Tab.Settings -> Icon(Icons.Rounded.Settings, null)
    }
}

@Composable
private fun Rail() {
    val model = LocalContext.current.model
    val colors = NavigationRailItemDefaults.colors(selectedIconColor = P.accent, selectedTextColor = P.accent, indicatorColor = P.code)
    NavigationRail(Modifier.fillMaxHeight(), containerColor = P.surface, windowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Vertical + WindowInsetsSides.Start)) {
        Spacer(Modifier.weight(1f))
        tabs.forEach { (t, label) -> NavigationRailItem(model.tab == t, { model.select(t) }, { TabIcon(t) }, label = { Text(label) }, colors = colors) }
        Spacer(Modifier.weight(1f))
        // *Send feedback* (UI.md "Feedback") at the rail's foot.
        NavigationRailItem(false, { model.sendFeedback() }, { Icon(Icons.Rounded.Feedback, null) }, label = { Text(t("Feedback")) }, colors = colors)
    }
}

@Composable
private fun Tabs(places: SaveableStateHolder, bar: Boolean) {
    val model = LocalContext.current.model
    Scaffold(
        containerColor = P.bg,
        bottomBar = {
            if (bar) NavigationBar(containerColor = P.surface) {
                val colors = NavigationBarItemDefaults.colors(selectedIconColor = P.accent, selectedTextColor = P.accent, indicatorColor = P.code)
                tabs.forEach { (t, label) -> NavigationBarItem(model.tab == t, { model.select(t) }, { TabIcon(t) }, label = { Text(label) }, colors = colors) }
            }
        },
    ) { pad ->
        Box(Modifier.padding(bottom = pad.calculateBottomPadding()).fillMaxSize()) {
            val tab = model.tab
            places.SaveableStateProvider(tab) {
                when (tab) {
                    Tab.Items -> ItemsScreen()
                    Tab.Watchtower -> WatchtowerScreen()
                    Tab.Inbox -> InboxScreen()
                    Tab.Settings -> SettingsScreen()
                }
            }
        }
    }
}

/** The detail pane before anything is open in it. */
@Composable
private fun Placeholder() {
    val model = LocalContext.current.model
    Column(Modifier.fillMaxSize().background(P.bg), verticalArrangement = Arrangement.Center) {
        when (model.tab) {
            Tab.Items, Tab.Watchtower -> EmptyState(Icons.Rounded.Key, t("Choose an item to see it here."))
            Tab.Inbox -> EmptyState(Icons.Rounded.Inbox, t("Save what people send you to a vault, or dismiss it."))
            Tab.Settings -> EmptyState(Icons.Rounded.Settings, t("Choose a setting to open it here."))
        }
    }
}

/** Errors, at the top until dismissed. */
@Composable
fun Banner() {
    val model = LocalContext.current.model
    val text = model.banner
    AnimatedVisibility(text != null, enter = fadeIn(), exit = fadeOut(), modifier = Modifier.statusBarsPadding().padding(12.dp)) {
        Row(
            Modifier.widthIn(max = 560.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(P.surface)
                .semantics { liveRegion = LiveRegionMode.Polite }.padding(start = 14.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(Icons.Rounded.ErrorOutline, null, tint = P.danger)
            Text(text ?: "", color = P.fg, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f).padding(vertical = 12.dp))
            model.bannerLeave?.takeIf { it.text == text }?.let { l -> TextButton(onClick = { model.askLeave(l.account, l.vault) }) { Text(t("Leave…"), color = P.accent) } }
            model.bannerUnsent?.takeIf { it.text == text }?.let { u -> TextButton(onClick = { model.review(u) }) { Text(t("Review…"), color = P.accent) } }
            IconButton(onClick = model::dismissBanner) { Icon(Icons.Rounded.Close, t("Dismiss"), tint = P.muted) }
        }
    }
    model.reviewing?.let { r ->
        AlertDialog(
            onDismissRequest = { model.reviewing = null },
            title = { Text(t("Drop changes to {name}?", "name" to vaultName(r.changes.name))) },
            text = { Text(unsentSummary(r.changes)) },
            confirmButton = { TextButton(onClick = { model.discard(r) }) { Text(t("Drop changes"), color = P.danger) } },
            dismissButton = { TextButton(onClick = { model.reviewing = null }) { Text(t("Cancel")) } },
        )
    }
}

/** A notice from an account's server (a change to its terms, say), once: said to be from the server. */
@Composable
private fun NoticeDialog() {
    val model = LocalContext.current.model
    val context = LocalContext.current
    val (a, n) = model.notice ?: return
    val url = n.url?.let(Uri::parse)
    // Return doesn't press either button (DESIGN "Notices"): it pops up while the person may be typing, and two
    // Returns would focus a button and press it. Space, D-pad centre and touch still do.
    val noEnter = Modifier.onPreviewKeyEvent { it.key == KeyCode.Enter || it.key == KeyCode.NumPadEnter }
    AlertDialog(
        onDismissRequest = {},
        title = { Text(t("A notice from {server}", "server" to a.server.substringAfter("://"))) },
        text = { Text(n.text, Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = { TextButton(onClick = { model.dismissNotice(a.id, n.id) }, noEnter) { Text(t("OK")) } },
        dismissButton = url?.host?.let { host ->
            {
                TextButton(onClick = {
                    model.dismissNotice(a.id, n.id)
                    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, url)) }
                }, noEnter) { Text(t("Read more on {host}", "host" to host)) }
            }
        },
    )
}

/** Confirm deleting an item in Recently Deleted for good. */
@Composable
private fun PurgeDialog() {
    val model = LocalContext.current.model
    val s = model.purging ?: return
    AlertDialog(
        onDismissRequest = { model.purging = null },
        title = { Text(t("Delete {title} for good?", "title" to s.title.ifEmpty { t("Untitled") })) },
        text = { Text(t("It's gone from every device, with its attachments and history. This can't be undone.")) },
        confirmButton = { TextButton(onClick = { model.purging = null; model.deleteForGood(s.ref) }) { Text(t("Delete for good"), color = P.danger) } },
        dismissButton = { TextButton(onClick = { model.purging = null }) { Text(t("Cancel")) } },
    )
}

/** A move of many items on its way (UI.md "Selecting many"): its step, then how it went. *Close* leaves it running. */
@Composable
private fun MovingDialog() {
    val model = LocalContext.current.model
    val m = model.moving?.takeIf { it.shown } ?: return
    val done = m.result != null
    fun close() { if (done) model.moving = null else m.shown = false }
    AlertDialog(
        onDismissRequest = ::close,
        title = { Text(t("Move to vault")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                val s = m.step
                Text(m.result ?: when (s) {
                    MoveStep.Checking -> t("Checking {n} items…", "n" to m.count)
                    is MoveStep.Files -> t("Re-encrypting attachments for {name} ({done} of {total})…", "name" to m.name, "done" to (s.done + 1u).toLong(), "total" to s.total.toLong())
                    MoveStep.Copying -> t("Copying {n} items to {name}…", "n" to m.count, "name" to m.name)
                    MoveStep.Removing -> t("Removing them from where they were…")
                }, color = P.fg)
                when {
                    done -> LinearProgressIndicator(progress = { 1f }, modifier = Modifier.fillMaxWidth(), color = P.accent)
                    s is MoveStep.Files -> LinearProgressIndicator(progress = { s.done.toFloat() / s.total.coerceAtLeast(1u).toFloat() }, modifier = Modifier.fillMaxWidth(), color = P.accent)
                    else -> LinearProgressIndicator(Modifier.fillMaxWidth(), color = P.accent)
                }
                m.failures.forEach { Text(it, color = P.danger, style = MaterialTheme.typography.bodyMedium) }
            }
        },
        confirmButton = { TextButton(onClick = ::close) { Text(if (done) t("Done") else t("Close")) } },
    )
}

/** Confirm leaving a vault, warning as the CLI does. */
@Composable
private fun LeaveDialog() {
    val model = LocalContext.current.model
    val r = model.leaving ?: return
    val c = r.check
    AlertDialog(
        onDismissRequest = { model.leaving = null },
        title = {
            Text(
                if (r.deletes) c.name?.let { t("Delete {name}?", "name" to vaultName(it)) } ?: t("Delete this vault?")
                else c.name?.let { t("Leave {name}?", "name" to vaultName(it)) } ?: t("Leave this vault?"),
            )
        },
        text = { Text(leaveWarning(r)) },
        confirmButton = { TextButton(onClick = { model.leave(r) }) { Text(if (r.deletes) t("Delete vault") else t("Leave vault"), color = P.danger) } },
        dismissButton = { TextButton(onClick = { model.leaving = null }) { Text(t("Cancel")) } },
    )
}

private fun leaveWarning(r: LeaveRequest): String {
    val c = r.check
    // A vault this device can't open has no name here: say which one by its id.
    var s = if (c.name == null) t("Vault {id}.", "id" to r.vault) + " " else ""
    val others = c.others
    s += when {
        r.deletes -> t("Nobody else can use this vault now, so it will be deleted for good, with everything in it.")
        others != null -> t("This takes you and your agents out of the vault. Everyone else in it keeps access: {names}.", "names" to others.joinToString(", "))
        else -> t("This takes you and your agents out of the vault. If nobody else uses it, it's deleted with everything in it.")
    }
    if (c.ownLogin) s += " " + t("It holds the login for your Plaintext account, with your password and Secret Key. You need both to sign in on a new device, so save your Emergency Kit somewhere else first.")
    if (c.onlyOwner) s += " " + t("You're its only owner: the others keep it, but nobody can add people to it or replace its key any more.")
    if (c.mayDelete) s += " " + t("It counts against your storage: if none of the others has room for it, it's deleted for everyone.")
    if (c.unsent && !r.deletes) s += " " + t("Changes to it that haven't reached the server yet are lost.")
    return s
}

private fun unsentSummary(c: UnsentChanges): String {
    val lines = mutableListOf<String>()
    if (c.changed.isNotEmpty()) {
        val items = "items" to c.changed.take(8).joinToString(", ")
        lines += if (c.changed.size > 8) t("Added or edited: {items} and {n} more", items, "n" to c.changed.size - 8) else t("Added or edited: {items}", items)
    }
    val deleted = c.deleted.toInt()
    if (deleted > 0) lines += t("{n} items deleted", "n" to deleted)
    if (c.renamed) lines += t("The vault's name, description or templates changed")
    // Ends in a colon when the list follows.
    val name = "name" to vaultName(c.name)
    val listed = lines.isNotEmpty()
    lines.add(0, if (c.unlisted) {
        if (listed) t("{name} isn't shared with you any more, so these changes on this device can't be sent:", name) else t("{name} isn't shared with you any more, so these changes on this device can't be sent.", name)
    } else {
        if (listed) t("You can only read {name} now, so these changes on this device can't be sent:", name) else t("You can only read {name} now, so these changes on this device can't be sent.", name)
    })
    lines += if (c.unlisted) t("This device has the only copy of these changes, so they can't be recovered once dropped.")
    else t("Dropping them downloads the vault again from the server. Copy out anything you want to keep first.")
    return lines.joinToString("\n")
}

/** Short confirmations ("Password copied"), with Undo where it applies. */
@Composable
fun ToastBar() {
    val model = LocalContext.current.model
    val toast = model.toast
    LaunchedEffect(toast?.id) {
        if (toast != null) {
            delay(if (toast.undo != null || toast.long) 5_000 else 2_500)
            if (model.toast?.id == toast.id) model.toast = null
        }
    }
    // Above the phone's tab bar; a wide window has none.
    BoxWithConstraints(Modifier.fillMaxSize().navigationBarsPadding(), contentAlignment = Alignment.BottomCenter) {
        AnimatedVisibility(toast != null, enter = fadeIn(), exit = fadeOut(), modifier = Modifier.padding(bottom = if (maxWidth >= WIDE_DP.dp) 24.dp else 88.dp)) {
            Row(
                Modifier.padding(horizontal = 16.dp).clip(RoundedCornerShape(12.dp)).background(P.fg)
                    .semantics { liveRegion = LiveRegionMode.Polite }.clickable { model.toast = null }
                    .padding(start = 16.dp, end = if (toast?.undo != null) 4.dp else 16.dp, top = 6.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(toast?.text ?: "", color = P.bg, modifier = Modifier.padding(vertical = 8.dp))
                toast?.undo?.let { undo -> TextButton(onClick = { undo(); model.toast = null }) { Text(t("Undo"), color = P.bg, fontWeight = androidx.compose.ui.text.font.FontWeight.Bold) } }
            }
        }
    }
}
