package com.borodutch.plaintext

import androidx.compose.foundation.background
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
import androidx.compose.material.icons.rounded.Add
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
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import uniffi.plaintext_ffi.AgentInfo
import uniffi.plaintext_ffi.Finding
import uniffi.plaintext_ffi.InboxContent
import uniffi.plaintext_ffi.InboxEntry
import uniffi.plaintext_ffi.Recipe
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.WatchItem
import uniffi.plaintext_ffi.generatePassword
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
            val empty = model.accounts.all { model.inbox[it.id].isNullOrEmpty() }
            if (empty) {
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.Center) {
                    EmptyState(Icons.Rounded.Inbox, t("Items people send you and your agents’ requests show up here."))
                }
            } else {
                LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    model.accounts.forEach { a ->
                        val entries = model.inbox[a.id].orEmpty()
                        if (entries.isEmpty()) return@forEach
                        if (model.accounts.size > 1) item { SectionTitle(accountLabel(a.server, a.username)) }
                        items(entries) { e -> InboxRow(a.id, e) }
                    }
                }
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
                else Text(lower(t("Not verified")), color = P.warn, style = MaterialTheme.typography.bodySmall)
                if (myAgent) Text(t("your agent"), color = P.muted, style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.weight(1f))
                e.expires?.let { Text(t("until {date}", "date" to dayText(it.toLong())), color = P.muted, style = MaterialTheme.typography.bodySmall) }
            }
            when (val c = e.content) {
                is InboxContent.Item -> {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Monogram(c.item.title, 36)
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
                is InboxContent.Unreadable -> Note(c.reason)
            }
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
            LazyColumn {
                items(model.core.items(account, null, query, false), key = { it.ref.key }) { s ->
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

@Composable
fun AgentsScreen() {
    val model = LocalContext.current.model
    var agents by remember { mutableStateOf(mapOf<String, List<AgentInfo>>()) }
    var creating by remember { mutableStateOf<String?>(null) }
    var disabling by remember { mutableStateOf<Pair<String, String>?>(null) }
    var loaded by remember { mutableStateOf(false) }
    suspend fun load() {
        agents = model.accounts.associate { a -> a.id to runCatching { model.call { it.agents(a.id) } }.getOrElse { model.show(it); emptyList() } }
        loaded = true
    }
    LaunchedEffect(Unit) { load() }
    Screen(t("Agents"), onBack = { model.pop() }) { m ->
        LazyColumn(m.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item { Text(t("An agent is an account for a script or an AI assistant.\n\nIt reaches only the vaults you give it, and asks you here when it needs more."), color = P.muted) }
            if (!loaded) item { Loading() }
            model.accounts.forEach { a ->
                item { SectionTitle(if (model.accounts.size > 1) accountLabel(a.server, a.username) else t("Your agents")) }
                items(agents[a.id].orEmpty(), key = { a.id + it.name }) { ag ->
                    Card {
                        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Icon(Icons.Rounded.Memory, null, tint = P.accent, modifier = Modifier.size(20.dp))
                                Spacer(Modifier.size(8.dp))
                                Text(ag.name, color = P.fg, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                                Switch(!ag.disabled, { if (!it) disabling = a.id to ag.name }, enabled = !ag.disabled)
                            }
                            ag.access.forEach { x -> Text(x.expires?.let { t("{vault}: {role}, until {date}", "vault" to vaultName(x.vaultName), "role" to lower(roleName(x.role)), "date" to dayText(it.toLong())) } ?: t("{vault}: {role}", "vault" to vaultName(x.vaultName), "role" to lower(roleName(x.role))), color = P.muted, style = MaterialTheme.typography.bodyMedium) }
                            Text(ag.lastActive?.let { t("Last active {date}", "date" to dateText(it.toLong() * 1000)) } ?: t("Not used yet"), color = P.muted, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
                item { TextButton(onClick = { creating = a.id }) { Icon(Icons.Rounded.Add, null); Spacer(Modifier.size(6.dp)); Text(t("New agent")) } }
            }
        }
    }
    creating?.let { acct -> NewAgentSheet(acct) { creating = null; model.act { load() } } }
    disabling?.let { (acct, name) ->
        AlertDialog(
            onDismissRequest = { disabling = null },
            title = { Text(t("Turn off {name}?", "name" to name)) },
            text = { Text(t("Its key stops working everywhere. This can't be undone; make a new agent if you need one again.")) },
            confirmButton = { TextButton(onClick = { disabling = null; model.act("agent/$acct/$name") { model.call { it.disableUser(acct, name) }; load() } }) { Text(t("Turn off"), color = P.danger) } },
            dismissButton = { TextButton(onClick = { disabling = null }) { Text(t("Cancel")) } },
        )
    }
}

private val NO_SHAREABLE_VAULT get() = t("Make another vault to share first.\n\nYour Account vault can't be shared: it holds the login for your Plaintext account.")
private fun alreadyInAll(name: String) = t("{name} already has access to every vault you can share.\n\nTo change what it can do, share that vault with it again from the vault's Members.", "name" to name)

/** Name → vault and role → expiry → the key, shown once. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun NewAgentSheet(account: String, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    // Never Personal: it holds this account's own login.
    val owned = model.vaults.filter { it.accountId == account && it.role == Role.OWNER && !it.isAccount }
    var name by remember { mutableStateOf("") }
    var vault by remember { mutableStateOf(owned.firstOrNull()?.id ?: "") }
    var role by remember { mutableStateOf(Role.READER) }
    var expiry by remember { mutableStateOf(0L) }
    var key by remember { mutableStateOf<String?>(null) }
    var keyWarning by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var vaultMenu by remember { mutableStateOf(false) }
    val server = model.account(account)?.server ?: ""
    // Not while creating: the key it makes is shown only once.
    ModalBottomSheet(onDismissRequest = { if (key == null && !busy) onDismiss() }, containerColor = P.bg, sheetState = heldSheetState { key != null || busy }) {
        Column(Modifier.navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(t("New agent"), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg)
            val k = key
            if (k != null) {
                Text(t("Agent key"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                CodeBlock(k, style = MaterialTheme.typography.bodyMedium.copy(textDirection = TextDirection.ContentOrLtr))
                SecondaryButton(t("Copy"), { model.copy(k, t("Agent key")) })
                keyWarning?.let { Note(it) }
                Text(t("This is the only time it's shown. Store it where the agent runs; anyone with it acts as {name}.", "name" to name.lowercase()), color = P.muted, style = MaterialTheme.typography.bodySmall)
                Text(t("Use it"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                CodeBlock("PLAINTEXT_SERVER=$server PLAINTEXT_AGENT_KEY=… API_TOKEN=\"pt://Vault/Item/password\" plaintext run -- ./deploy.sh", style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
                Text(t("For an AI assistant, add the MCP server: command plaintext, argument mcp, with the first two variables."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                PrimaryButton(t("Done"), onDismiss)
            } else {
                Field(t("Name"), name, { name = it.lowercase() }, kind = Input.Username, placeholder = "deploy-bot")
                Text(t("Vault"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                if (owned.isEmpty()) Text(NO_SHAREABLE_VAULT, color = P.muted) else Box {
                    SecondaryButton(owned.firstOrNull { it.id == vault }?.name?.let(::vaultName) ?: t("Choose a vault"), { vaultMenu = true })
                    DropdownMenu(vaultMenu, { vaultMenu = false }) { owned.forEach { v -> DropdownMenuItem({ Text(vaultName(v.name)) }, { vault = v.id; vaultMenu = false }) } }
                }
                Text(t("Role"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    listOf(Role.READER, Role.WRITER).forEachIndexed { i, r -> SegmentedButton(role == r, { role = r }, SegmentedButtonDefaults.itemShape(i, 2)) { Text(roleName(r)) } }
                }
                Text(t("Expires"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                ExpiryPicker(expiry) { expiry = it }
                ErrorNote(error)
                PrimaryButton(t("Create"), {
                    busy = true
                    error = null
                    val (n, v, r) = Triple(name, vault, role)
                    model.act {
                        try {
                            val made = model.call { it.createAgent(account, n, v, r, expiresAt(expiry)) }
                            keyWarning = made.warning?.let { t(it) }
                            key = made.key
                            model.reload()
                        } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                    }
                }, enabled = validUsername(name) && vault.isNotEmpty(), busy = busy)
            }
        }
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
    val breachKnown = breachCheck && !checking && breachError == null
    fun check() {
        if (checking) return
        checking = true
        breachError = null
        model.act {
            try { model.runBreachCheck() } catch (e: Exception) { breachError = errorText(e) } finally { checking = false }
            // Turned off while it ran.
            if (!model.vault.breachCheck) model.breached = emptyMap()
        }
    }
    LaunchedEffect(Unit) { if (breachCheck && model.breached.isEmpty()) check() }
    // Leaving for the site can lock the app, so the new password goes into the item's history first (the current
    // one stays as it is): a lock can't lose it.
    fun fix(w: WatchItem) {
        if ("fix" in model.running) return
        val ref = ItemRef(w.accountId, w.vaultId, w.id)
        val data = runCatching { model.core.item(ref.account, ref.vault, ref.item) }.getOrNull() ?: return
        data.password = generatePassword(Recipe.Random(20u, true, true))
        model.act("fix") {
            model.call { it.keepPassword(ref.account, ref.vault, ref.item, data.password) }
            if (model.locked) return@act
            model.reload()
            model.push(Route.Edit(ref.account, ref.vault, ref.item, data))
            data.urls.firstOrNull()?.let { openUrl(context, it) }
        }
    }
    fun canEdit(w: WatchItem) = model.vault(w.accountId, w.vaultId)?.role.let { it != null && it != Role.READER }
    Column(Modifier.fillMaxSize()) {
        TabTitle(t("Watchtower"))
        LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp), maxItemsInEachRow = 3) {
                    Stat(t("Weak"), items(Finding.WEAK).size, Modifier.weight(1f))
                    Stat(t("Reused"), items(Finding.REUSED).size, Modifier.weight(1f))
                    Stat(t("Breached"), if (breachKnown) breached.size else null, Modifier.weight(1f))
                    Stat(t("Unsecured"), items(Finding.UNSECURED).size, Modifier.weight(1f))
                    Stat(t("No 2FA"), items(Finding.NO_TWO_FACTOR).size, Modifier.weight(1f))
                }
            }
            item {
                Card {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(t("Check for breached passwords"), color = P.fg, modifier = Modifier.weight(1f))
                            // An app-wide setting: see [Model.restricted].
                            Switch(breachCheck, enabled = !model.restricted, onCheckedChange = { on -> breachCheck = on; model.vault.breachCheck = on; if (on) check() else { breachError = null; model.breached = emptyMap() } })
                        }
                        if (checking) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp); Text(t("Checking…"), color = P.muted)
                        }
                        breachError?.takeIf { breachCheck && !checking }?.let {
                            ErrorNote(it)
                            TextButton(onClick = ::check) { Text(t("Try again")) }
                        }
                        Text(t("Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this device, never the password."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
            // Title, items, whether a new password fixes them.
            val groups = listOf(
                Triple(t("Breached"), breached.map { s -> WatchItem(s.accountId, s.vaultId, s.id, s.title, t("Seen in {n} breaches", "n" to (model.breached[s.ref.key] ?: 0uL).toLong()), emptyList(), 0u) }, true),
                Triple(t("Weak passwords"), items(Finding.WEAK), true),
                Triple(t("Reused passwords"), items(Finding.REUSED), true),
                Triple(t("Unsecured websites"), items(Finding.UNSECURED), false),
                Triple(t("Two-factor available"), items(Finding.NO_TWO_FACTOR), false),
            )
            groups.forEach { (title, list, fixable) ->
                if (list.isEmpty()) return@forEach
                item { SectionTitle(title) }
                items(list, key = { title + it.accountId + it.vaultId + it.id }) { w ->
                    Row(
                        Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(P.surface)
                            .clickable { model.open(Route.Item(ItemRef(w.accountId, w.vaultId, w.id))) }.heightIn(min = 60.dp).padding(horizontal = 12.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Monogram(w.title, 34)
                        Column(Modifier.weight(1f)) {
                            Text(w.title.ifEmpty { t("Untitled") }, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content))
                            Text(if (w.reusedWith > 0u) t("Used in {n} other items", "n" to w.reusedWith.toLong()) else w.subtitle, color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
                        }
                        if (fixable && canEdit(w)) TextButton(onClick = { fix(w) }) { Text(t("Change")) }
                    }
                }
            }
            if (model.watch.isEmpty() && breached.isEmpty() && (!breachCheck || breachKnown)) item {
                Row(Modifier.padding(vertical = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(Icons.Rounded.Shield, null, tint = P.accent); Text(t("Nothing to fix. Nice."), color = P.accent)
                }
            }
        }
    }
}

@Composable
private fun Stat(label: String, n: Int?, modifier: Modifier) {
    Column(
        modifier.widthIn(min = 96.dp).clip(RoundedCornerShape(12.dp)).background(P.surface).heightIn(min = 64.dp).padding(8.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
    ) {
        Text(n?.toString() ?: "–", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = if ((n ?: 0) > 0) P.warn else P.fg)
        // Hyphenated: a long word ("Скомпрометированные") would otherwise break anywhere in a narrow tile.
        Text(label, style = MaterialTheme.typography.labelMedium.copy(hyphens = Hyphens.Auto, lineBreak = LineBreak.Paragraph), color = P.muted, textAlign = TextAlign.Center)
    }
}
