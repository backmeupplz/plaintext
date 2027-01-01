package com.borodutch.plaintext

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Inbox
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.Verified
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.plaintext_ffi.AgentAccess
import uniffi.plaintext_ffi.AgentApproval
import uniffi.plaintext_ffi.AgentChanges
import uniffi.plaintext_ffi.AgentContents
import uniffi.plaintext_ffi.AgentEvent
import uniffi.plaintext_ffi.AgentInfo
import uniffi.plaintext_ffi.AgentPolicy
import uniffi.plaintext_ffi.MergePreview
import uniffi.plaintext_ffi.Finding
import uniffi.plaintext_ffi.InboxContent
import uniffi.plaintext_ffi.InboxEntry
import uniffi.plaintext_ffi.ItemSummary
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.Recipe
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.VaultGrant
import uniffi.plaintext_ffi.VaultInfo
import uniffi.plaintext_ffi.WatchItem
import uniffi.plaintext_ffi.generatePassword
import uniffi.plaintext_ffi.itemBrand
import uniffi.plaintext_ffi.validUsername

/** A tab's title bar. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TabTitle(title: String) {
    TopAppBar(title = { Text(title, fontWeight = FontWeight.SemiBold) }, colors = TopAppBarDefaults.topAppBarColors(containerColor = P.bg, titleContentColor = P.fg))
}

// ---------- Inbox ----------

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun InboxScreen() {
    val model = LocalContext.current.model
    Column(Modifier.fillMaxSize()) {
        TabTitle(t("Inbox"))
        PullToRefreshBox(isRefreshing = model.syncing, onRefresh = { model.syncAll(asked = true) }, modifier = Modifier.fillMaxSize()) {
            val empty = model.accounts.all { model.inbox[it.id].isNullOrEmpty() && model.approvals[it.id].isNullOrEmpty() }
            AskToNotify(!empty && model.approvals.values.any { it.isNotEmpty() })
            if (empty) {
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.Center) {
                    EmptyState(Icons.Rounded.Inbox, t("Items people send you and your agents’ requests show up here."))
                }
            } else {
                LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    model.accounts.forEach { a ->
                        val entries = model.inbox[a.id].orEmpty()
                        val waiting = model.approvals[a.id].orEmpty()
                        if (entries.isEmpty() && waiting.isEmpty()) return@forEach
                        if (model.accounts.size > 1) item { SectionTitle(accountLabel(a.server, a.username)) }
                        items(waiting, key = { "approval/" + a.id + it.id }) { x -> ApprovalCard(a.id, x) }
                        items(entries) { e -> key(e.id) { InboxRow(a.id, e) } } // a dialog left open stays with its entry
                    }
                }
            }
        }
    }
}

/** Once a session waits ([waiting]), ask to notify about the next ones (Android 13 and later), once per run. */
@Composable
private fun AskToNotify(waiting: Boolean) {
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(waiting) {
        if (!waiting || Approvals.allowed(context) || context.model.askedToNotify) return@LaunchedEffect
        context.model.askedToNotify = true
        // The permission dialog mustn't lock the app ("Lock immediately").
        context.model.external = true
        ask.launch(Manifest.permission.POST_NOTIFICATIONS)
    }
}

/** One of your agents' sessions waiting to be let into a vault that asks you first: Allow (while that session
 *  lasts, up to 12 hours) or Turn down (that session). As linux/src/inbox.rs's card. */
@Composable
private fun ApprovalCard(account: String, x: AgentApproval) {
    val model = LocalContext.current.model
    val key = "inbox/$account/${x.id}"
    val busy = key in model.running
    // Empty: it didn't say which vault.
    val vault = x.vaultName.takeIf { it.isNotEmpty() }?.let { vaultName(it) }
    fun answer(allow: Boolean) = model.act(key) {
        // Refused because it's gone meanwhile (the session ended, or it asked again): read again, it isn't there, so
        // it's off the Inbox all the same. Any other failure shows.
        val answered = try { model.call { it.answerApproval(account, x.id, allow) }; true } catch (e: PlaintextException) {
            if (e is PlaintextException.Network || e is PlaintextException.Locked) throw e
            val now = runCatching { model.call { it.approvals(account) } }.getOrNull()
            if (now == null || now.any { it.id == x.id }) throw e
            false
        }
        model.dropApproval(account, x.id, answered)
        // Locked meanwhile: no names over the lock screen.
        if (!model.locked) model.flash(when {
            !answered -> t("{name}'s session isn't waiting any more", "name" to x.agent)
            !allow -> t("Turned down {name}'s session", "name" to x.agent)
            vault != null -> t("{name} can open {vault} in this session", "name" to x.agent, "vault" to vault)
            else -> t("{name} can open a vault in this session", "name" to x.agent)
        })
    }
    Card {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Rounded.Memory, null, tint = P.muted, modifier = Modifier.size(18.dp))
                Text(x.agent, color = P.fg, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                Text(t("your agent"), color = P.muted, style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.weight(1f))
                Text(dateText(x.asked.toLong() * 1000), color = P.muted, style = MaterialTheme.typography.bodySmall)
            }
            Text(
                if (vault != null) t("A new session of {name} wants to open {vault} and checks with you first. Allow it only if you just started it, or expected it to run now.", "name" to x.agent, "vault" to vault)
                else t("A new session of {name} wants to open a vault and checks with you first. Allow it only if you just started it, or expected it to run now.", "name" to x.agent),
                color = P.fg,
            )
            if (x.session.isNotEmpty()) SelectionContainer {
                Text(t("Session {code}: the agent shows the same code where it waits.", "code" to x.session), color = P.muted, style = MaterialTheme.typography.bodySmall)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                PrimaryButton(t("Allow"), { answer(true) }, Modifier.weight(1f), enabled = !busy, busy = busy)
                TextButton(onClick = { answer(false) }, Modifier.unobscured(), enabled = !busy) { Text(t("Turn down"), color = P.danger) }
            }
        }
    }
}

@Composable
private fun InboxRow(account: String, e: InboxEntry) {
    val model = LocalContext.current.model
    var saveMenu by remember { mutableStateOf(false) }
    var grant by remember { mutableStateOf(false) }
    var picking by remember { mutableStateOf(false) }
    var joining by remember { mutableStateOf(false) }
    // "Your agent" only when the agent is also verified: the server alone could claim an agent is yours (audit finding 11).
    val myAgent = e.fromAgentOfMine && e.verified
    // One key for everything done to this entry: a second tap can't save it twice, or save what's being dismissed.
    val key = "inbox/$account/${e.id}"
    val busy = key in model.running
    // Gone from the server once saved or dismissed: off the list now, not after the sync.
    fun drop() = model.dropInbox(account, e.id)
    fun dismiss() = model.act(key) { model.call { it.dismissMessage(account, e.id) }; drop(); model.syncAll() }
    Card {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(if (myAgent) Icons.Rounded.Memory else Icons.Rounded.Person, null, tint = P.muted, modifier = Modifier.size(18.dp))
                Text(e.from, color = P.fg, fontWeight = FontWeight.SemiBold)
                if (e.verified) Icon(Icons.Rounded.Verified, t("Verified"), tint = P.accent, modifier = Modifier.size(16.dp))
                // Nobody signs a team's invite: no mark either way.
                else if (e.content !is InboxContent.TeamInvite) Text(lower(t("Not verified")), color = P.warn, style = MaterialTheme.typography.bodySmall)
                if (myAgent) Text(t("your agent"), color = P.muted, style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.weight(1f))
                e.expires?.let { Text(t("until {date}", "date" to dayText(it.toLong())), color = P.muted, style = MaterialTheme.typography.bodySmall) }
            }
            when (val c = e.content) {
                is InboxContent.Item -> {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        ItemTile(c.item.title, itemBrand(c.item.title, c.item.urls, c.item.kind, c.item.sections), account, "", 36)
                        Column { Text(c.item.title.ifEmpty { t("Untitled") }, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content)); Text(kindName(c.item.kind), color = P.muted, style = MaterialTheme.typography.bodySmall) }
                    }
                    Row {
                        Box {
                            TextButton(onClick = { saveMenu = true }, enabled = !busy) { Text(t("Save to vault")) }
                            DropdownMenu(saveMenu, { saveMenu = false }) {
                                model.vaults.filter { it.accountId == account && it.role != null && it.role != Role.READER }.forEach { v ->
                                    DropdownMenuItem({ Text(vaultName(v.name)) }, {
                                        saveMenu = false
                                        model.act(key) { model.call { it.saveFromInbox(account, e.id, v.id) }; drop(); model.syncAll(); model.flash(t("Saved")) }
                                    })
                                }
                            }
                        }
                        Spacer(Modifier.weight(1f))
                        TextButton(onClick = ::dismiss, enabled = !busy) { Text(t("Dismiss"), color = P.danger) }
                    }
                }
                is InboxContent.Request -> {
                    Text(c.text, color = P.fg)
                    // Only your own (verified) agents ask for access; from anyone else it's a lure.
                    if (!myAgent) Note(t("Only your own agents can ask for access, so this request can't be granted here."))
                    FlowRow {
                        if (myAgent) {
                            TextButton(onClick = { grant = true }, enabled = !busy) { Text(t("Give access to a vault…")) }
                            TextButton(onClick = { picking = true }) { Text(t("Send an item…")) }
                        }
                        TextButton(onClick = ::dismiss, enabled = !busy) { Text(t("Dismiss"), color = P.danger) }
                    }
                }
                is InboxContent.TeamInvite -> {
                    Text(t("{owner}’s team {team} invites you.", "owner" to e.from, "team" to c.name), color = P.fg)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        PrimaryButton(t("Join"), { joining = true }, Modifier.weight(1f), enabled = !busy, busy = busy)
                        TextButton(onClick = {
                            model.act(key) {
                                // Refused, it may be gone: the sync finds out.
                                try { model.call { it.declineTeam(account, e.id) } } catch (x: Exception) { model.syncAll(); throw x }
                                drop()
                                model.syncAll()
                                model.flash(t("Declined {owner}’s team {team}.", "owner" to e.from, "team" to c.name))
                            }
                        }, enabled = !busy) { Text(t("Decline"), color = P.danger) }
                    }
                }
                is InboxContent.Unreadable -> Note(c.reason)
            }
        }
    }
    val invite = e.content as? InboxContent.TeamInvite
    if (joining && invite != null) Confirm(
        t("Join {owner}'s team {team}?", "owner" to e.from, "team" to invite.name),
        t("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it."),
        t("Join"), { joining = false }, danger = false,
    ) {
        model.act(key) {
            try { model.call { it.joinTeam(account, e.id) } } catch (x: Exception) { model.syncAll(); throw x }
            drop()
            model.syncAll()
            model.flash(t("You’re in {owner}’s team {team} now.", "owner" to e.from, "team" to invite.name))
        }
    }
    if (grant) AlertDialog(
        onDismissRequest = { grant = false },
        title = { Text(t("Give {name} access to", "name" to e.from)) },
        text = {
            Column {
                // Never Personal: it holds this account's own login.
                val shareable = model.vaults.filter { it.accountId == account && it.role == Role.OWNER && !it.isAccount }
                // Not the ones it's in already: giving it view access there would lower a writer and replace the vault key.
                val offered = shareable.filter { e.from !in it.withAccess }
                if (shareable.isEmpty()) Text(NO_SHAREABLE_VAULT, color = P.muted)
                else if (offered.isEmpty()) Text(alreadyInAll(e.from), color = P.muted)
                offered.forEach { v ->
                    Text(t("{name} (can view)", "name" to vaultName(v.name)), color = P.fg, modifier = Modifier.fillMaxWidth().clickable {
                        grant = false
                        model.act(key) {
                            // Only adds: refused when another device gave it access since this one synced, which then shows.
                            try { model.call { it.addMember(account, v.id, e.from, Role.READER) } } catch (x: Exception) { model.reload(); throw x }
                            model.call { it.dismissMessage(account, e.id) }
                            drop()
                            model.syncAll()
                            model.flash(t("{name} can view it now", "name" to e.from))
                        }
                    }.padding(vertical = 14.dp))
                }
            }
        },
        confirmButton = { TextButton(onClick = { grant = false }) { Text(t("Cancel")) } },
    )
    if (picking) PickItemSheet(account, e.from) { picking = false }
}

/** Pick one item of an account to send someone. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PickItemSheet(account: String, to: String, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    var query by remember { mutableStateOf("") }
    // The top bar's progress is behind the sheet: it shows its own, and sends one item at a time.
    val key = "send/$account/$to"
    // Shown in the sheet: the banner is behind it.
    var error by remember { mutableStateOf<String?>(null) }
    ModalBottomSheet(onDismissRequest = { if (key !in model.running) onDismiss() }, containerColor = P.bg, sheetState = heldSheetState { key in model.running }) {
        Column(Modifier.navigationBarsPadding()) {
            Row(Modifier.padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(t("Send to {name}", "name" to to), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg, modifier = Modifier.weight(1f))
                if (key in model.running) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            }
            Field(t("Search"), query, { query = it }, modifier = Modifier.padding(16.dp))
            error?.let { Column(Modifier.padding(horizontal = 16.dp)) { ErrorNote(it) } }
            val items = remember(account, query, model.version) { model.core.items(account, null, query, false) }
            LazyColumn(state = rememberListState(items)) {
                items(items, key = { it.ref.key }) { s ->
                    ItemRow(s) {
                        error = null
                        model.track(key) {
                            try {
                                model.call { it.sendItem(account, s.vaultId, s.id, to, null) }
                                model.flash(t("Sent {title} to {name}", "title" to s.title, "name" to to))
                                onDismiss()
                            } catch (e: Exception) { error = errorText(e) }
                        }
                    }
                }
            }
        }
    }
}

// ---------- Agents ----------

/** Agents worth a row: one removed (turned off, with no vault left) is gone for good. */
internal fun listed(l: List<AgentInfo>) = l.filter { !(it.disabled && it.access.isEmpty()) }

/** An agent's activity with Load more's pages after the first (which a reload reads again): older than its last
 *  event, without repeats. */
internal fun activity(first: List<AgentEvent>, older: List<AgentEvent>): List<AgentEvent> {
    val end = first.lastOrNull()?.seq ?: ULong.MAX_VALUE
    return first + older.filter { it.seq < end }
}

/** "Last active …", or "Not used yet". */
private fun lastUsed(s: ULong?) = s?.let { t("Last active {date}", "date" to dateText(it.toLong() * 1000)) } ?: t("Not used yet")

@Composable
fun AgentsScreen() {
    val model = LocalContext.current.model
    var creating by remember { mutableStateOf<String?>(null) }
    // Back from an agent's page: what it showed is there already.
    val loaded = model.agents.isNotEmpty()
    var said by remember { mutableStateOf(false) }
    // Read again after each sync or change, which bumps the version (Settings syncs on the way in, so child agents
    // show: only once their vaults are on this device). An error is said once a visit, not after every sync.
    LaunchedEffect(model.version) { model.loadAgents(quiet = said); said = true }
    Screen(t("Agents"), onBack = { model.pop() }) { m ->
        LazyColumn(m.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item { Text(t("An agent is an account for a script or an AI assistant.\n\nIt reaches only the vaults you give it, and asks you here when it needs more."), color = P.muted) }
            if (!loaded) item { Loading() }
            model.accounts.forEach { a ->
                item { SectionTitle(if (model.accounts.size > 1) accountLabel(a.server, a.username) else t("Your agents")) }
                items(listed(model.agents[a.id].orEmpty()), key = { a.id + it.name }) { ag -> AgentRow(a.id, ag) }
                item { TextButton(onClick = { creating = a.id }) { Icon(Icons.Rounded.Add, null); Spacer(Modifier.size(6.dp)); Text(t("New agent")) } }
            }
        }
    }
    creating?.let { acct -> NewAgentSheet(acct) { creating = null; model.act { model.loadAgents() } } }
}

/** An agent's row: its name, its access in a line, when it was last used, its switch; it opens its page. */
@Composable
private fun AgentRow(account: String, ag: AgentInfo) {
    val model = LocalContext.current.model
    var access = when (ag.access.size) {
        0 -> t("No vaults")
        1 -> ag.access[0].let { x -> vaultName(x.vaultName) + " · " + lower(levelText(x.policy.contents)) + rest(x.policy, null) }
        else -> t("{n} vaults", "n" to ag.access.size)
    }
    if (ag.children.isNotEmpty()) access += " · " + t("{n} child agents", "n" to ag.children.size)
    val verified = "$account/${ag.name}" in model.verifiedAgents
    Card(Modifier.clip(RoundedCornerShape(12.dp)).clickable { model.push(Route.Agent(account, ag.name)) }) {
        Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Rounded.Memory, null, tint = if (ag.disabled) P.muted else P.accent, modifier = Modifier.size(20.dp))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(ag.name, color = P.fg, fontWeight = FontWeight.Medium)
                Text(access, color = P.muted, style = MaterialTheme.typography.bodyMedium)
                Text(if (ag.disabled) t("Turned off") else if (!verified) t("Not verified") else lastUsed(ag.lastActive), color = P.muted, style = MaterialTheme.typography.bodySmall)
            }
            AgentSwitch(account, ag)
            Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, null, tint = P.muted)
        }
    }
}

/** Its on/off switch: off is for good, so it asks first. */
@Composable
private fun AgentSwitch(account: String, ag: AgentInfo) {
    val model = LocalContext.current.model
    val key = "agent/$account/${ag.name}"
    var asking by remember { mutableStateOf(false) }
    Switch(!ag.disabled, { if (!it) asking = true }, enabled = !ag.disabled && key !in model.running)
    if (asking) AlertDialog(
        onDismissRequest = { asking = false },
        title = { Text(t("Turn off {name}?", "name" to ag.name)) },
        text = {
            Text(when (ag.children.size) {
                0 -> t("Its key stops working everywhere. This can't be undone; make a new agent if you need one again.")
                1 -> t("Its key stops working everywhere, and its child agent goes too, with its copies. This can't be undone; make a new agent if you need one again.")
                else -> t("Its key stops working everywhere, and its child agents go too, with their copies. This can't be undone; make a new agent if you need one again.")
            })
        },
        confirmButton = { TextButton(modifier = Modifier.unobscured(), onClick = { asking = false; model.act(key) { model.call { it.disableUser(account, ag.name) }; model.loadAgents() } }) { Text(t("Turn off"), color = P.danger) } },
        dismissButton = { TextButton(onClick = { asking = false }) { Text(t("Cancel")) } },
    )
}

/** A line of the agent's page on the surface: [title], [subtitle] under it, and [end] after them. */
@Composable
private fun PageRow(title: String, subtitle: String, modifier: Modifier = Modifier, end: @Composable () -> Unit = {}) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(P.surface).then(modifier).heightIn(min = 60.dp).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, color = P.fg, style = MaterialTheme.typography.bodyLarge)
            Text(subtitle, color = P.muted, style = MaterialTheme.typography.bodySmall)
        }
        end()
    }
}

@Composable
private fun Small(text: String) = Text(text, color = P.muted, style = MaterialTheme.typography.bodySmall)

/** The agent's page (UI.md "Agents", as linux/src/agents.rs): whether it's on, its access per vault, more vaults,
 *  its child agents, what it did lately, and Remove agent. */
@Composable
fun AgentScreen(r: Route.Agent) {
    val model = LocalContext.current.model
    val (account, name) = r.account to r.name
    val ag = model.agents[account]?.let(::listed)?.firstOrNull { it.name == name }
    LaunchedEffect(model.version) { model.loadAgents(quiet = true) }
    // Removed, here or elsewhere, or signed out.
    LaunchedEffect(ag == null) { if (ag == null) model.stack.remove(r) }
    if (ag == null) return
    val key = "agent/$account/$name"
    val actKey = "$key/activity"
    val busy = key in model.running
    val managed = shareable(model, account)
    // Only a verified agent can be given a vault (its keys are checked against the ones you compared).
    val verified = "$account/$name" in model.verifiedAgents
    var changing by remember { mutableStateOf<String?>(null) }
    var giving by remember { mutableStateOf(false) }
    var clearing by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    var removingChild by remember { mutableStateOf<String?>(null) }
    // Vaults and agents both change when access is given or taken: the version it bumps reads the agents again.
    val reload: suspend () -> Unit = { model.reload() }
    val events = activity(ag.activity, r.older)
    val more = r.more ?: ag.moreActivity
    Screen(name, onBack = { model.pop() }) { m ->
        LazyColumn(m.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item { PageRow(if (ag.disabled) t("Turned off") else t("On"), lastUsed(ag.lastActive)) { AgentSwitch(account, ag) } }
            if (!ag.disabled && !verified) item {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Note(t("This agent isn't verified, so it can't be given a vault."))
                    TextButton(onClick = { model.push(Route.Verify(account, name)) }) { Text(t("Verify")) }
                }
            }

            // Its access, a row per vault; one this account owns opens Change.
            item { SectionTitle(t("Access")) }
            if (ag.access.isEmpty()) item { Text(t("It has no vaults of yours."), color = P.muted) }
            items(ag.access, key = { "vault/" + it.vaultId }) { x ->
                val mine = !ag.disabled && managed.any { it.id == x.vaultId }
                PageRow(vaultName(x.vaultName), levelText(x.policy.contents) + rest(x.policy, x.expires), if (mine && !busy) Modifier.clickable { changing = x.vaultId } else Modifier) {
                    if (mine) Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, null, tint = P.muted)
                }
            }
            if (!ag.disabled && verified && managed.any { v -> ag.access.none { it.vaultId == v.id } }) item {
                TextButton(onClick = { giving = true }, enabled = !busy) { Text(t("Give access to more vaults")) }
            }
            item { Column(verticalArrangement = Arrangement.spacedBy(6.dp)) { Enforced() } }

            // The child agents it made, each reading only copies of a few of its items (DESIGN "Agents").
            if (ag.children.isNotEmpty()) {
                item { SectionTitle(t("Child agents")) }
                items(ag.children, key = { "child/" + it.name }) { c ->
                    val until = c.expires?.let { " · " + t("until {date}", "date" to dayText(it.toLong())) }.orEmpty()
                    val ask = if (c.ask) " · " + t("asks you first") else ""
                    val items = if (c.items.isEmpty()) t("No items") else c.items.joinToString(", ")
                    PageRow(c.name, items + "\n" + levelText(c.level) + ask + until + " · " + lastUsed(c.lastActive)) {
                        IconButton(onClick = { removingChild = c.name }, enabled = "agent/$account/${c.name}" !in model.running) {
                            Icon(Icons.Rounded.Delete, t("Remove {name}", "name" to c.name), tint = P.muted)
                        }
                    }
                }
                item {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Small(t("{name} made these for its scripts. Each reads only up-to-date copies of the items listed.", "name" to name))
                        Small(t("They never get more than {name} may, and stop when {name}'s own access ends.", "name" to name))
                    }
                }
            }

            // What it did, from the logs of the vaults you own, newest first, a page at a time.
            item { SectionTitle(t("Activity")) }
            if (events.isEmpty()) item { Text(t("Nothing yet. What it opens, uses and changes in your vaults shows here."), color = P.muted) }
            else {
                items(events) { e -> PageRow(e.text, vaultName(e.vaultName) + " · " + dateText(e.ts.toLong() * 1000)) }
                item {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (more) TextButton(onClick = {
                            val before = events.last().seq
                            model.act(actKey) {
                                val page = model.call { it.agentActivity(account, name, before) }
                                r.older += page.events
                                r.more = page.more
                            }
                        }, enabled = actKey !in model.running) { Text(t("Load more")) }
                        TextButton(onClick = { clearing = true }, enabled = actKey !in model.running) { Text(t("Clear activity"), color = P.danger) }
                    }
                }
            }
            item { Small(t("What it used comes from Plaintext's own tools. Code of its own could leave that out.")) }

            item { TextButton(onClick = { removing = true }, enabled = !busy, modifier = Modifier.fillMaxWidth()) { Text(t("Remove agent"), color = P.danger) } }
        }
    }
    changing?.let { vault ->
        val x = ag.access.firstOrNull { it.vaultId == vault }
        if (x == null) changing = null
        else ChangeAccessSheet(account, ag, x, reload) { changing = null }
    }
    if (giving) {
        val more = managed.filter { v -> ag.access.none { it.vaultId == v.id } }
        if (more.isEmpty()) giving = false
        else MoreVaultsSheet(account, ag, more, reload) { giving = false }
    }
    if (clearing) AlertDialog(
        onDismissRequest = { clearing = false },
        title = { Text(t("Clear {name}'s activity?", "name" to name)) },
        text = { Text(t("It's deleted for good from the vaults you own.\n\nEach vault's own activity notes that you cleared it.")) },
        confirmButton = {
            TextButton(modifier = Modifier.unobscured(), onClick = {
                clearing = false
                model.act(actKey) {
                    model.call { it.clearAgentActivity(account, name) }
                    r.older = emptyList()
                    r.more = null
                    model.flash(t("Activity cleared"))
                    model.loadAgents()
                }
            }) { Text(t("Clear"), color = P.danger) }
        },
        dismissButton = { TextButton(onClick = { clearing = false }) { Text(t("Cancel")) } },
    )
    removingChild?.let { child ->
        AlertDialog(
            onDismissRequest = { removingChild = null },
            title = { Text(t("Remove {name}?", "name" to child)) },
            text = { Text(t("Its key stops working everywhere and its copies are deleted. This can't be undone.")) },
            confirmButton = {
                TextButton(modifier = Modifier.unobscured(), onClick = {
                    removingChild = null
                    model.act("agent/$account/$child") {
                        model.call { it.removeChild(account, child) }
                        model.flash(t("Removed {name}", "name" to child))
                        model.loadAgents()
                    }
                }) { Text(t("Remove"), color = P.danger) }
            },
            dismissButton = { TextButton(onClick = { removingChild = null }) { Text(t("Cancel")) } },
        )
    }
    if (removing) {
        // Its key stops working and it leaves every vault this account owns; whole sentences, one after another.
        val vaults = ag.access.filter { x -> managed.any { it.id == x.vaultId } }.map { it.vaultId to vaultName(it.vaultName) }
        var text = when (vaults.size) {
            0 -> t("Its key stops working everywhere.")
            1 -> t("Its key stops working everywhere, and {vault} gets a new key.", "vault" to vaults[0].second)
            else -> t("Its key stops working everywhere, and the {n} vaults it's in get new keys.", "n" to vaults.size)
        }
        when (ag.children.size) {
            0 -> {}
            1 -> text += " " + t("Its child agent goes too, with its copies.")
            else -> text += " " + t("Its {n} child agents go too, with their copies.", "n" to ag.children.size)
        }
        text += " " + t("This can't be undone.")
        AlertDialog(
            onDismissRequest = { removing = false },
            title = { Text(t("Remove {name}?", "name" to name)) },
            text = { Text(text) },
            confirmButton = {
                TextButton(modifier = Modifier.unobscured(), onClick = {
                    removing = false
                    val off = ag.disabled
                    model.act(key) {
                        // Off first: its key stops working at once, whatever happens to the rest. Each vault is tried
                        // even if one fails, and the page is read again either way, so Remove can simply be tried again.
                        if (!off) model.call { it.disableUser(account, name) }
                        val failed = vaults.filter { (v, _) -> runCatching { model.call { it.revoke(account, v, name) } }.isFailure }.map { it.second }
                        model.flash(if (failed.isEmpty()) t("Removed {name}", "name" to name) else t("{name} is off, but taking it out of {vaults} failed: try Remove again", "name" to name, "vaults" to failed.joinToString(", ")))
                        reload()
                    }
                }) { Text(t("Remove"), color = P.danger) }
            },
            dismissButton = { TextButton(onClick = { removing = false }) { Text(t("Cancel")) } },
        )
    }
}

private val NO_SHAREABLE_VAULT get() = t("Make another vault to share first.\n\nYour Account vault can't be shared: it holds the login for your Plaintext account.")
private fun alreadyInAll(name: String) = t("{name} already has access to every vault you can share.\n\nTo change what it can do, share that vault with it again from the vault's Members.", "name" to name)

/** The vaults an agent can be given: never Account, which holds this account's own login. */
private fun shareable(model: Model, account: String) = model.vaults.filter { it.accountId == account && it.role == Role.OWNER && !it.isAccount }

// What an agent may see and change in a vault (DESIGN "Agents"), in linux/src/agents.rs's words.
private fun seeName(c: AgentContents) = when (c) {
    AgentContents.NAMES -> t("Names only")
    AgentContents.USE -> t("Use without seeing")
    AgentContents.SEE -> t("See")
}
private fun seeHelp(c: AgentContents) = when (c) {
    AgentContents.NAMES -> t("Titles, usernames, websites, tags and field names")
    AgentContents.USE -> t("Secrets go into commands, never shown to it")
    AgentContents.SEE -> t("Everything, as someone who can view")
}
private fun changeName(c: AgentChanges) = when (c) {
    AgentChanges.NONE -> t("Nothing")
    AgentChanges.ADD -> t("Add new items")
    AgentChanges.EDIT -> t("Edit")
    AgentChanges.DELETE -> t("Edit and delete")
}
private fun changeHelp(c: AgentChanges) = when (c) {
    AgentChanges.NONE -> t("It can't change the vault")
    AgentChanges.ADD -> t("Never changes or deletes an item")
    AgentChanges.EDIT -> t("Changes and merges items, deletes none (merged copies go to Archive)")
    AgentChanges.DELETE -> t("Deleted items go to Recently Deleted")
}
private fun levelText(c: AgentContents) = when (c) {
    AgentContents.NAMES -> t("Names only")
    AgentContents.USE -> t("Uses without seeing")
    AgentContents.SEE -> t("Sees contents")
}

/** The summary after what it may see: " · adds items · tagged x · until …". */
private fun rest(p: AgentPolicy, expires: ULong?): String {
    var s = " · " + when (p.changes) {
        AgentChanges.NONE -> t("no changes")
        AgentChanges.ADD -> t("adds items")
        AgentChanges.EDIT -> t("edits")
        AgentChanges.DELETE -> t("edits and deletes")
    }
    if (p.tags.isNotEmpty()) s += " · " + t("tagged {tags}", "tags" to p.tags.joinToString(", "))
    if (p.ask) s += " · " + t("asks you first")
    if (p.compare && p.contents == AgentContents.NAMES) s += " · " + t("compares values")
    if (expires != null) {
        val d = "date" to dayText(expires.toLong())
        s += " · " + if (expires.toLong() * 1000 > System.currentTimeMillis()) t("until {date}", d) else t("expired {date}", d)
    }
    return s
}

/** What it may see and change in one vault, as it's being chosen: the tags as typed, split when used. */
private class Access(p: AgentPolicy) {
    var see by mutableStateOf(p.contents)
    var change by mutableStateOf(p.changes)
    var tags by mutableStateOf(p.tags)
    var ask by mutableStateOf(p.ask)
    var compare by mutableStateOf(p.compare && p.contents == AgentContents.NAMES)
    fun policy() = AgentPolicy(see, change, tags.map { it.trim() }.filter { it.isNotEmpty() }, ask, compare && see == AgentContents.NAMES)
}

/** A new grant's starting point: secrets used, never shown, nothing changed. An organizer sees names only. */
private fun start(organizer: Boolean) = Access(AgentPolicy(if (organizer) AgentContents.NAMES else AgentContents.USE, AgentChanges.NONE, emptyList(), false, false))

@Composable
private fun Help(text: String) = Text(text, color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 12.dp))

@Composable
private fun AccessControls(a: Access, organizer: Boolean) {
    Column(Modifier.padding(bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        // An organizer (#1551) sees names only whatever this says, so it can't be changed here.
        ChoiceRow(t("Can see"), a.see.ordinal, AgentContents.entries.map { it.ordinal to seeName(it) }, enabled = !organizer) {
            a.see = AgentContents.entries[it]
            // Only with names only: where it may use secrets, it could compare a value it chose with the others'.
            if (a.see != AgentContents.NAMES) a.compare = false
        }
        Help(seeHelp(a.see))
        ChoiceRow(t("Can change"), a.change.ordinal, AgentChanges.entries.map { it.ordinal to changeName(it) }) { a.change = AgentChanges.entries[it] }
        Help(changeHelp(a.change))
        TagsField(t("Only items tagged (optional)"), a.tags, { a.tags = it }, Modifier.padding(horizontal = 12.dp, vertical = 8.dp))
        SwitchRow(t("Ask me first"), a.ask) { a.ask = it }
        Help(t("Each time it starts, it waits for you to allow it in your Inbox"))
        SwitchRow(t("Let it compare values"), a.compare, enabled = a.see == AgentContents.NAMES) { a.compare = it }
        Help(t("With names only, it sees fingerprints instead of values. It can tell which items share a password, never what it is."))
    }
}

/** [vaults], each with a switch: a ticked one is in [ticked] and shows what the agent may do there. */
@Composable
private fun VaultChecklist(vaults: List<VaultInfo>, ticked: MutableMap<String, Access>, organizer: Boolean) {
    Text(t("Vaults"), color = P.muted, style = MaterialTheme.typography.labelLarge)
    Text(t("Tick the vaults it may use, then choose what it may do in each."), color = P.muted, style = MaterialTheme.typography.bodySmall)
    vaults.forEach { v ->
        key(v.id) {
            Card {
                Column(Modifier.padding(vertical = 4.dp)) {
                    SwitchRow(vaultName(v.name), v.id in ticked) { if (it) ticked[v.id] = start(organizer) else ticked.remove(v.id) }
                    ticked[v.id]?.let { AccessControls(it, organizer) }
                }
            }
        }
    }
}

/** The ticked vaults of [vaults] and their access. */
private fun grants(vaults: List<VaultInfo>, ticked: Map<String, Access>) = vaults.mapNotNull { v -> ticked[v.id]?.let { VaultGrant(v.id, it.policy()) } }

/** An agent sheet: its title, then [content], scrolling; it stays up while [held]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AgentSheet(title: String, held: () -> Boolean, onDismiss: () -> Unit, content: @Composable () -> Unit) {
    ModalBottomSheet(onDismissRequest = { if (!held()) onDismiss() }, containerColor = P.bg, sheetState = heldSheetState(held)) {
        Column(Modifier.navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg)
            content()
        }
    }
}

/** Name → the vaults it may use, each with its access → expiry → the key, shown once. */
@Composable
private fun NewAgentSheet(account: String, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    val owned = shareable(model, account)
    var name by remember { mutableStateOf("") }
    val ticked = remember { mutableStateMapOf<String, Access>() }
    var expiry by remember { mutableStateOf(0L) }
    var key by remember { mutableStateOf<String?>(null) }
    var keyWarning by remember { mutableStateOf<String?>(null) }
    // Names only in every vault: it gets the locked-down way to run it.
    var blind by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val server = model.account(account)?.server ?: ""
    // Not while creating: the key it makes is shown only once.
    AgentSheet(t("New agent"), { key != null || busy }, onDismiss) {
        val k = key
        if (k != null) {
            Text(t("Agent key"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            CodeBlock(k, style = MaterialTheme.typography.bodyMedium.copy(textDirection = TextDirection.ContentOrLtr))
            SecondaryButton(t("Copy"), { model.copy(k, t("Agent key")) })
            keyWarning?.let { Note(it) }
            Text(t("This is the only time it's shown. Store it where the agent runs; anyone with it acts as {name}.", "name" to name.lowercase()), color = P.muted, style = MaterialTheme.typography.bodySmall)
            Text(t("Use it"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            val code = if (blind) "export PLAINTEXT_SERVER=$server\nexport PLAINTEXT_AGENT_KEY=…\nclaude -p \"Tidy up my vaults\" --tools \"\" \\\n  --strict-mcp-config --allowedTools mcp__plaintext \\\n  --mcp-config '{\"mcpServers\":{\"plaintext\":{\"command\":\"plaintext\",\"args\":[\"mcp\"]}}}'"
                else "PLAINTEXT_SERVER=$server PLAINTEXT_AGENT_KEY=… API_TOKEN=\"pt://Vault/Item/password\" plaintext run -- ./deploy.sh"
            CodeBlock(code, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
            Text(
                if (blind) t("It sees names only, so give the assistant only the Plaintext MCP server (command plaintext, argument mcp, with the first two variables), as above.\n\nGive it no shell or file access: with a shell it could use the key to read contents.")
                else t("For an AI assistant, add the MCP server: command plaintext, argument mcp, with the first two variables."),
                color = P.muted, style = MaterialTheme.typography.bodySmall,
            )
            PrimaryButton(t("Done"), onDismiss)
        } else {
            Field(t("Name"), name, { name = it.lowercase() }, kind = Input.Username, placeholder = "deploy-bot")
            if (owned.isEmpty()) Text(NO_SHAREABLE_VAULT, color = P.muted) else VaultChecklist(owned, ticked, false)
            Text(t("Expires"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            ExpiryPicker(expiry) { expiry = it }
            Enforced()
            ErrorNote(error)
            PrimaryButton(t("Create"), {
                busy = true
                error = null
                val (n, g) = name to grants(owned, ticked)
                model.act {
                    try {
                        val made = model.call { it.createAgentWith(account, n, g, expiresAt(expiry)) }
                        keyWarning = made.warning?.let { t(it) }
                        blind = g.all { it.policy.contents == AgentContents.NAMES }
                        key = made.key
                        model.reload()
                    } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                }
            }, enabled = validUsername(name) && owned.any { it.id in ticked }, busy = busy)
        }
    }
}

/** What's enforced and what's only kept by Plaintext's tools, in short paragraphs. */
@Composable
private fun Enforced() {
    listOf(
        t("Keys and the server enforce which vaults it's in, what it may change, Add new items only, and Ask me first."),
        t("What it may see, comparing values and tag limits hold only in Plaintext's own tools. Its key opens each whole vault, so code of its own could read everything there."),
        t("With code of its own, an agent that may change a vault could also make items vanish from it, as anyone who may change it can."),
    ).forEach { Text(it, color = P.muted, style = MaterialTheme.typography.bodySmall) }
}

/** Change what an agent may do in one vault, or take the vault away. */
@Composable
private fun ChangeAccessSheet(account: String, ag: AgentInfo, x: AgentAccess, reload: suspend () -> Unit, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    val a = remember { Access(if (ag.organizer) x.policy.copy(contents = AgentContents.NAMES) else x.policy) }
    val was = remember { a.policy() }
    // Its expiry first ("Until …") when it has one, kept as it is (-1), then the usual choices.
    val options = x.expires?.let { listOf(-1L to t("Until {date}", "date" to dayText(it.toLong()))) }.orEmpty() + expiries()
    val first = if (x.expires != null) -1L else 0L
    var expiry by remember { mutableStateOf(first) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var taking by remember { mutableStateOf(false) }
    val vault = vaultName(x.vaultName)
    AgentSheet(t("{name} in {vault}", "name" to ag.name, "vault" to vault), { busy }, onDismiss) {
        Card { Column(Modifier.padding(vertical = 4.dp)) { AccessControls(a, ag.organizer) } }
        Text(t("Expires"), color = P.muted, style = MaterialTheme.typography.labelLarge)
        ExpiryPicker(expiry, options) { expiry = it }
        Text(t("Taking away all its changes gives the vault a new key, as when someone is removed."), color = P.muted, style = MaterialTheme.typography.bodySmall)
        ErrorNote(error)
        PrimaryButton(t("Save"), {
            busy = true
            error = null
            val (p, until) = a.policy() to (if (expiry == -1L) x.expires else expiresAt(expiry))
            model.act {
                try {
                    model.call { it.setAgentAccess(account, x.vaultId, ag.name, p, until) }
                    model.flash(t("Changed what {name} may do", "name" to ag.name))
                    onDismiss()
                } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                reload()
            }
        }, enabled = a.policy() != was || expiry != first, busy = busy)
        TextButton(onClick = { taking = true }, enabled = !busy, modifier = Modifier.fillMaxWidth()) { Text(t("Take {vault} away", "vault" to vault), color = P.danger) }
    }
    if (taking) AlertDialog(
        onDismissRequest = { taking = false },
        title = { Text(t("Take {vault} away from {name}?", "vault" to vault, "name" to ag.name)) },
        text = { Text(t("The vault gets a new key, so its key can't open anything added from now on.")) },
        confirmButton = {
            TextButton(onClick = {
                taking = false
                onDismiss()
                model.act("agent/$account/${ag.name}") {
                    model.call { it.revoke(account, x.vaultId, ag.name) }
                    model.flash(t("Took {vault} away from {name}", "vault" to vault, "name" to ag.name))
                    reload()
                }
            }) { Text(t("Take away"), color = P.danger) }
        },
        dismissButton = { TextButton(onClick = { taking = false }) { Text(t("Cancel")) } },
    )
}

/** More vaults for an agent: the same checklist as New agent's. */
@Composable
private fun MoreVaultsSheet(account: String, ag: AgentInfo, vaults: List<VaultInfo>, reload: suspend () -> Unit, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    val ticked = remember { mutableStateMapOf<String, Access>() }
    var expiry by remember { mutableStateOf(0L) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    AgentSheet(t("More vaults for {name}", "name" to ag.name), { busy }, onDismiss) {
        VaultChecklist(vaults, ticked, ag.organizer)
        Text(t("Expires"), color = P.muted, style = MaterialTheme.typography.labelLarge)
        ExpiryPicker(expiry) { expiry = it }
        ErrorNote(error)
        PrimaryButton(t("Give access"), {
            busy = true
            error = null
            val (g, until) = grants(vaults, ticked) to expiresAt(expiry)
            model.act {
                try {
                    g.forEach { v -> model.call { it.setAgentAccess(account, v.vaultId, ag.name, v.policy, until) } }
                    model.flash(t("Gave {name} more vaults", "name" to ag.name))
                    onDismiss()
                } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                // Also after a failure: the vaults given before it drop out of the list.
                reload()
            }
        }, enabled = vaults.any { it.id in ticked }, busy = busy)
    }
}

// ---------- Watchtower ----------

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun WatchtowerScreen() {
    val context = LocalContext.current
    val model = context.model
    var breachCheck by remember { mutableStateOf(model.vault.breachCheck) }
    var checking by remember { mutableStateOf(false) }
    // A check that didn't finish: its count would be wrong, so the card says so instead.
    var breachError by remember { mutableStateOf<String?>(null) }
    fun items(f: Finding) = model.watch.filter { f in it.findings }
    val breached = model.core.items(null, null, "", false).filter { model.breached[it.ref.key] != null }
    val breachKnown = breachCheck && !checking && model.breachCounted
    fun check() {
        if (checking) return
        checking = true
        breachError = null
        model.act {
            // Again if it was turned off and on while the list of sites came: that one wasn't kept.
            try { do model.runBreachCheck() while (model.vault.breachCheck && !model.sitesKnown && !model.locked) } catch (e: Exception) { breachError = errorText(e) } finally { checking = false }
            // Turned off while it ran.
            if (!model.vault.breachCheck) model.forgetBreaches()
        }
    }
    LaunchedEffect(Unit) { if (breachCheck && (model.breached.isEmpty() || !model.sitesKnown)) check() }
    // Leaving for the site can lock the app, so the new password goes into the item's history first (the current
    // one stays as it is): a lock can't lose it.
    fun fix(ref: ItemRef) {
        if ("fix" in model.running) return
        val data = runCatching { model.core.item(ref.account, ref.vault, ref.item) }.getOrNull() ?: return
        data.password = generatePassword(Recipe.Random(20u, true, true))
        model.act("fix") {
            model.call { it.keepPassword(ref.account, ref.vault, ref.item, data.password) }
            if (model.locked) return@act
            model.reload()
            model.push(Route.Edit(ref.account, ref.vault, ref.item, data, fresh = true))
            data.urls.firstOrNull()?.let { openUrl(context, it) }
        }
    }
    // The group of copies whose Merge… is open.
    var merging by remember { mutableStateOf<MergePreview?>(null) }
    merging?.let { MergeDialog(it) { merging = null } }
    fun findingName(f: Finding) = when (f) {
        Finding.BREACHED_SITE -> t("Breached sites")
        Finding.EXPIRING -> t("Expired or expiring soon")
        Finding.DUPLICATE -> t("Duplicates")
        Finding.NO_TWO_FACTOR -> t("Two-factor available")
        Finding.PASSKEY_AVAILABLE -> t("Passkey available")
        Finding.WEAK -> t("Weak passwords")
        Finding.REUSED -> t("Reused passwords")
        Finding.UNSECURED -> t("Unsecured websites")
    }
    fun sub(w: WatchItem, f: Finding?) = when (f) {
        Finding.EXPIRING -> dayText(w.expires.toLong()).let { if (w.expired) t("Expired {date}", "date" to it) else t("Expires {date}", "date" to it) }
        Finding.BREACHED_SITE -> "${w.breach} · ${dayText(w.breachDay.toLong())}"
        else -> w.subtitle
    }
    val state = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // The page's lines by their key, so that a count, and an item's page, can bring the list they're about into view.
    val lines = ArrayList<Pair<String, @Composable () -> Unit>>()
    fun item(key: String, content: @Composable () -> Unit) { lines += key to content }
    fun section(f: Finding?, title: String) = item("section/$f") { SectionTitle(title) }
    fun at(f: Finding?) = lines.indexOfFirst { it.first == "section/$f" }
    item("counts") {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp), maxItemsInEachRow = 3) {
            // [f]: its list, null the breached passwords'.
            @Composable
            fun count(label: String, n: Int?, f: Finding?) = Stat(label, n, Modifier.weight(1f)) { scope.launch { at(f).let { if (it >= 0) state.animateScrollToItem(it) } } }
            count(t("Weak"), items(Finding.WEAK).size, Finding.WEAK)
            count(t("Reused"), items(Finding.REUSED).size, Finding.REUSED)
            count(t("Breached"), if (breachKnown) breached.size else null, null)
            count(t("Breached sites"), if (breachCheck && !checking && model.sitesKnown) items(Finding.BREACHED_SITE).size else null, Finding.BREACHED_SITE)
            count(t("Unsecured"), items(Finding.UNSECURED).size, Finding.UNSECURED)
            count(t("Expiring"), items(Finding.EXPIRING).size, Finding.EXPIRING)
            count(t("Duplicates"), items(Finding.DUPLICATE).size, Finding.DUPLICATE)
            count(t("No 2FA"), items(Finding.NO_TWO_FACTOR).size, Finding.NO_TWO_FACTOR)
            count(t("No passkey"), items(Finding.PASSKEY_AVAILABLE).size, Finding.PASSKEY_AVAILABLE)
        }
    }
    item("check") {
        Card {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(t("Check for breached passwords and sites"), color = P.fg, modifier = Modifier.weight(1f))
                    // An app-wide setting: see [Model.restricted].
                    Switch(breachCheck, enabled = !model.restricted, onCheckedChange = { on -> breachCheck = on; model.vault.breachCheck = on; if (on) check() else { breachError = null; model.forgetBreaches() } })
                }
                if (checking) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp); Text(t("Checking…"), color = P.muted)
                }
                breachError?.takeIf { breachCheck && !checking }?.let {
                    ErrorNote(it)
                    TextButton(onClick = ::check) { Text(t("Try again")) }
                }
                Text(t("Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this device, never the password."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                Text(t("It also downloads Have I Been Pwned’s list of breached sites and compares it with your items here, so nobody learns which sites you use."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    if (model.watch.isEmpty() && breached.isEmpty() && (!breachCheck || (breachKnown && breachError == null))) item("none") {
        Row(Modifier.padding(vertical = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Rounded.Shield, null, tint = P.accent); Text(t("Nothing to fix. Nice."), color = P.accent)
        }
    }
    /** An item: opens it, with a button for each of [acts] on [f] where it can be edited. */
    fun row(key: String, account: String, vault: String, id: String, title: String, sub: String, f: Finding?, acts: List<WatchAct>) = item("$key/$account/$vault/$id") {
        val ref = ItemRef(account, vault, id)
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(P.surface)
                .clickable { model.open(Route.Item(ref)) }.heightIn(min = 60.dp).padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            val name = title.ifEmpty { t("Untitled") }
            Monogram(title, 34)
            Column(Modifier.weight(1f)) {
                Text(name, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content))
                Text(sub, color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
            }
            if (acts.isNotEmpty() && model.canEdit(account, vault)) Column(horizontalAlignment = Alignment.End) {
                acts.forEach { act ->
                    if (act == WatchAct.Change) return@forEach TextButton(onClick = { fix(ref) }) { Text(t("Change")) }
                    if (f == null) return@forEach
                    val off = act == WatchAct.Dismiss
                    val two = f == Finding.NO_TWO_FACTOR
                    // The visible text stays the button's name; the action says which item it's for.
                    val label = when {
                        off && two -> t("Stop suggesting two-factor for {title}", "title" to name)
                        off -> t("Dismiss this for {title}", "title" to name)
                        two -> t("Suggest two-factor for {title} again", "title" to name)
                        else -> t("Show this for {title} again", "title" to name)
                    }
                    TextButton(
                        onClick = { model.dismiss(f, ref, title, off) },
                        enabled = "dismiss/${ref.key}/$f" !in model.running,
                        modifier = Modifier.semantics { onClick(label = label, action = null) },
                    ) { Text(if (off) t("Dismiss") else t("Show again")) }
                }
            }
        }
    }
    fun group(f: Finding, vararg acts: WatchAct) {
        val (title, list) = findingName(f) to items(f)
        if (list.isEmpty()) return
        section(f, title)
        list.forEach { w -> row(title, w.accountId, w.vaultId, w.id, w.title, sub(w, f), f, acts.toList()) }
    }
    if (breached.isNotEmpty()) section(null, t("Breached"))
    breached.forEach { s -> row("Breached", s.accountId, s.vaultId, s.id, s.title, t("Seen in {n} breaches", "n" to (model.breached[s.ref.key] ?: 0uL).toLong()), null, listOf(WatchAct.Change)) }
    group(Finding.BREACHED_SITE, WatchAct.Change, WatchAct.Dismiss)
    group(Finding.WEAK, WatchAct.Change)
    /** Merge… for [copies], asked about in its dialog. */
    @Composable
    fun Merge(copies: List<ItemSummary>) = TextButton(
        onClick = { merging = model.mergePreview(copies.map { it.ref }) },
        enabled = Model.MERGING !in model.running,
        modifier = Modifier.semantics { onClick(label = t("Merge the copies of {title}", "title" to copies.first().title.ifEmpty { t("Untitled") }), action = null) },
    ) { Text(t("Merge…")) }
    // The reused passwords, each over its items, with Merge… for those that are one login saved more than once.
    if (model.reused.isNotEmpty()) section(Finding.REUSED, findingName(Finding.REUSED))
    model.reused.forEach { g ->
        val first = g.items.first().ref.key
        item("same/$first") { Text(t("Same password in {n} items", "n" to g.items.size), color = P.fg, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 6.dp).semantics { heading() }) }
        g.items.forEach { i -> row("reused", i.accountId, i.vaultId, i.id, i.title, model.secondary(i), Finding.REUSED, listOf(WatchAct.Change)) }
        if (g.same.isNotEmpty() && g.same.all { model.canEdit(it.accountId, it.vaultId) }) item("merge/$first") {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) { Merge(g.same) }
        }
    }
    group(Finding.UNSECURED)
    group(Finding.EXPIRING, WatchAct.Dismiss)
    // The groups of copies, each with Merge… and Dismiss for all of it.
    if (model.duplicates.isNotEmpty()) section(Finding.DUPLICATE, findingName(Finding.DUPLICATE))
    model.duplicates.forEach { g ->
        g.items.forEach { i -> row("copy", i.accountId, i.vaultId, i.id, i.title, copyText(i), null, emptyList()) }
        val first = g.items.first()
        if (model.canEdit(g.accountId, g.vaultId)) item("copies/${g.accountId}/${g.vaultId}/${first.id}") {
            val name = first.title.ifEmpty { t("Untitled") }
            Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), horizontalArrangement = Arrangement.End) {
                TextButton(
                    onClick = { model.dismiss(Finding.DUPLICATE, first.ref, first.title, true, g.items.map { it.id }) },
                    enabled = "dismiss/${first.ref.key}/${Finding.DUPLICATE}" !in model.running,
                    modifier = Modifier.semantics { onClick(label = t("Dismiss this for {title}", "title" to name), action = null) },
                ) { Text(t("Dismiss")) }
                if (g.items.distinctBy { it.kind }.size == 1) Merge(g.items)
            }
        }
    }
    group(Finding.NO_TWO_FACTOR, WatchAct.Dismiss)
    group(Finding.PASSKEY_AVAILABLE, WatchAct.Dismiss)
    if (model.dismissed.isNotEmpty()) item("dismissed") { SectionTitle(t("Dismissed")) }
    model.dismissed.forEach { w -> w.findings.forEach { f -> row("off/$f", w.accountId, w.vaultId, w.id, w.title, findingName(f), f, listOf(WatchAct.ShowAgain)) } }
    // The licence both lists ask for (CC BY 4.0).
    item("licence") {
        Column(Modifier.padding(vertical = 8.dp)) {
            Text(t("The lists of breached sites and of sites that take passkeys come from Have I Been Pwned and 2factorauth (CC BY 4.0)."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            Row { listOf("haveibeenpwned.com", "passkeys.2fa.directory").forEach { h -> TextButton(onClick = { openUrl(context, "https://$h") }) { Text(h, style = MaterialTheme.typography.bodySmall) } } }
        }
    }
    // Show in Watchtower was pressed on an item: its list first.
    LaunchedEffect(model.watchAt) {
        val f = model.watchAt ?: return@LaunchedEffect
        at(f).let { if (it >= 0) state.scrollToItem(it) }
        model.watchAt = null // last: it ends this
    }
    Column(Modifier.fillMaxSize()) {
        TabTitle(t("Watchtower"))
        LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), state, verticalArrangement = Arrangement.spacedBy(10.dp)) {
            items(lines, key = { it.first }) { it.second() }
        }
    }
}

/** What a Watchtower row's button does: a new password, or its finding no longer (or again) shown. */
private enum class WatchAct { Change, Dismiss, ShowAgain }

/** One of a group of copies: what it is and when it changed. */
private fun copyText(i: ItemSummary) = listOf(i.subtitle, t("Changed {date}", "date" to dayText(i.updated.toLong() / 1000))).filter { it.isNotEmpty() }.joinToString(" · ")

/** Merge… (UI.md "Merging") for a group of copies or the selection: which one to keep, asked first, with who would see
 *  something new in its vault. */
@Composable
fun MergeDialog(of: MergePreview, close: () -> Unit) {
    val model = LocalContext.current.model
    val wide = LocalWide.current
    var keep by remember(of) { mutableStateOf(0) }
    fun about(i: ItemSummary): String {
        val account = if (model.accounts.size > 1) model.account(i.accountId)?.let { accountLabel(it.server, it.username) } else null
        return listOfNotNull(i.subtitle, vaultName(i.vaultName), account, t("Changed {date}", "date" to dayText(i.updated.toLong() / 1000))).filter { it.isNotEmpty() }.joinToString(" · ")
    }
    AlertDialog(
        onDismissRequest = close,
        title = { Text(t("Merge {n} items into one?", "n" to of.rows.size)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(t("Which one do you want to keep?"), color = P.fg)
                of.rows.forEachIndexed { n, r ->
                    Choice(keep == n, { keep = n }) {
                        Text(r.item.title.ifEmpty { t("Untitled") }, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content))
                        Text(about(r.item), color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
                    }
                }
                val r = of.rows[keep]
                if (r.readers.isNotEmpty()) Text(t("It stays in {vault}, so these people and agents will see everything in it: {names}", "vault" to vaultName(r.item.vaultName), "names" to r.readers.joinToString(", ")), color = P.fg)
                Text(t("It gets everything the others have that it doesn’t. The others go to Recently Deleted."), color = P.muted)
                if (of.passwordsDiffer) Text(t("Their passwords are different. The one you keep stays in use, and the others go to its password history."), color = P.muted)
            }
        },
        confirmButton = {
            val items = of.rows.map { it.item }
            TextButton(modifier = Modifier.unobscured(), onClick = { close(); model.merge(items - items[keep], items[keep], opens = wide) }) { Text(t("Merge")) }
        },
        dismissButton = { TextButton(onClick = close) { Text(t("Cancel")) } },
    )
}

/** A count, and with any, the button that brings its list into view. */
@Composable
private fun Stat(label: String, n: Int?, modifier: Modifier, onClick: () -> Unit) {
    Column(
        modifier.widthIn(min = 96.dp).clip(RoundedCornerShape(12.dp)).background(P.surface)
            .then(if ((n ?: 0) > 0) Modifier.clickable(role = androidx.compose.ui.semantics.Role.Button, onClick = onClick) else Modifier).heightIn(min = 64.dp).padding(8.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
    ) {
        Text(n?.toString() ?: "–", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = if ((n ?: 0) > 0) P.warn else P.fg)
        // Hyphenated: a long word ("Скомпрометированные") would otherwise break anywhere in a narrow tile.
        Text(label, style = MaterialTheme.typography.labelMedium.copy(hyphens = Hyphens.Auto, lineBreak = LineBreak.Paragraph), color = P.muted, textAlign = TextAlign.Center)
    }
}
