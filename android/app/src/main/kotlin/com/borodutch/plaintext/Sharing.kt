package com.borodutch.plaintext

import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PersonAdd
import androidx.compose.material.icons.rounded.Verified
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import uniffi.plaintext_ffi.AuditData
import uniffi.plaintext_ffi.MemberInfo
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.SharePart
import uniffi.plaintext_ffi.SharedLink
import uniffi.plaintext_ffi.VaultInfo

fun roleName(r: Role?) = when (r) {
    Role.OWNER -> t("Can manage")
    Role.WRITER -> t("Can edit")
    Role.READER -> t("Can view")
    null -> t("Access ended")
}

/** Expiry choices, in seconds from now (0 = never). */
fun expiries() = listOf(0L to t("Never"), 86_400L to t("In a day"), 604_800L to t("In a week"), 2_592_000L to t("In 30 days"))
fun expiresAt(seconds: Long): ULong? = if (seconds == 0L) null else (System.currentTimeMillis() / 1000 + seconds).toULong()

/** Initials in small circles: who a vault is shared with. */
@Composable
fun Avatars(names: List<String>) {
    Row(horizontalArrangement = Arrangement.spacedBy((-6).dp)) {
        names.take(4).forEach { n ->
            Box(Modifier.size(24.dp).clip(CircleShape).background(P.code).border(2.dp, P.surface, CircleShape), contentAlignment = Alignment.Center) {
                Text(n.take(1).uppercase(), style = MaterialTheme.typography.labelSmall, color = P.muted)
            }
        }
        if (names.size > 4) Text("+${names.size - 4}", style = MaterialTheme.typography.labelSmall, color = P.muted, modifier = Modifier.padding(start = 10.dp))
    }
}

@Composable
fun VaultsScreen() {
    val model = LocalContext.current.model
    var creating by remember { mutableStateOf<String?>(null) }
    var name by remember { mutableStateOf("") }
    Screen(t("Vaults and sharing"), onBack = { model.pop() }) { m ->
        LazyColumn(m) {
            model.accounts.forEach { a ->
                item { SectionTitle(if (model.accounts.size > 1) accountLabel(a.server, a.username) else t("Vaults")) }
                items(model.vaults.filter { it.accountId == a.id }, key = { it.key }) { v ->
                    Row(
                        Modifier.fillMaxWidth().clickable { model.push(Route.Vault(v.accountId, v.id)) }.heightIn(min = 64.dp).padding(horizontal = 16.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Icon(if (v.members.size > 1) Icons.Rounded.Group else Icons.Rounded.Lock, null, tint = P.accent)
                        Column(Modifier.weight(1f)) {
                            Text(vaultName(v.name), color = P.fg)
                            Text("${t("{n} items", "n" to v.itemCount.toInt())} · ${roleName(v.role)}", color = P.muted, style = MaterialTheme.typography.bodySmall)
                        }
                        if (v.members.size > 1) Avatars(v.members)
                    }
                }
                // Vaults the last sync couldn't update or that count against this account's storage.
                a.problems.zip(a.problemVaults).forEach { (p, vault) ->
                    if (vault != null) item {
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 16.dp, end = 8.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Icon(Icons.Rounded.ErrorOutline, null, tint = P.warn)
                            Text(model.problemText(p), color = P.fg, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f).padding(vertical = 8.dp))
                            TextButton(onClick = { model.askLeave(a.id, vault) }) { Text(t("Leave…")) }
                        }
                    }
                }
                item {
                    TextButton(onClick = { creating = a.id; name = "" }, modifier = Modifier.padding(horizontal = 8.dp)) {
                        Icon(Icons.Rounded.Add, null); Spacer(Modifier.size(6.dp)); Text(t("New vault"))
                    }
                }
            }
        }
    }
    creating?.let { acct ->
        AlertDialog(
            onDismissRequest = { creating = null },
            title = { Text(t("New vault")) },
            text = { Field(t("Name"), name, { name = it }) },
            confirmButton = {
                TextButton(enabled = name.isNotBlank(), onClick = {
                    creating = null
                    val n = name
                    model.act("new-vault/$acct") { model.call { it.createVault(acct, n) }; model.reload() }
                }) { Text(t("Create")) }
            },
            dismissButton = { TextButton(onClick = { creating = null }) { Text(t("Cancel")) } },
        )
    }
}

/** A vault's activity, newest first, as the server keeps it (the last 1000); only its owners may read it. */
@Composable
fun ActivityScreen(account: String, vault: String) {
    val model = LocalContext.current.model
    var entries by remember { mutableStateOf<List<AuditData>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(account, vault) {
        runCatching { model.call { it.audit(account, vault) } }.onSuccess { entries = it }.onFailure { error = errorText(it) }
    }
    Screen(t("Activity"), onBack = { model.pop() }) { m ->
        val list = entries
        when {
            error != null -> Text(error!!, color = P.muted, modifier = m.padding(16.dp))
            list == null -> Box(m.fillMaxSize(), contentAlignment = Alignment.Center) { Loading() }
            list.isEmpty() -> Text(t("Nothing has happened in this vault yet."), color = P.muted, modifier = m.padding(16.dp))
            else -> LazyColumn(m.fillMaxSize(), contentPadding = PaddingValues(vertical = 8.dp)) {
                items(list) { e ->
                    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
                        Text(e.text, color = P.fg)
                        Text(dateText(e.ts.toLong() * 1000), color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
    }
}

/** Whether you can add people to a vault and change their access. Never the Account vault: it holds the account's login. */
val VaultInfo.shareable get() = role == Role.OWNER && !isAccount

/** Over a vault's list: who's in it, and *Share* (or *Members*, when you can only see them), which opens its people. */
@Composable
fun VaultBar(v: VaultInfo) {
    val model = LocalContext.current.model
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (v.members.size > 1) Avatars(v.members)
        Text("${t("{n} members", "n" to v.members.size)} · ${roleName(v.role)}", color = P.muted, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        FilledTonalButton(onClick = { model.open(Route.Vault(v.accountId, v.id)) }) {
            Icon(if (v.shareable) Icons.Rounded.PersonAdd else Icons.Rounded.Group, null, Modifier.size(18.dp))
            Spacer(Modifier.size(8.dp))
            Text(if (v.shareable) t("Share") else t("Members"))
        }
    }
}

/** What someone may do in a vault from now on, in a toast. */
private fun nowCan(name: String, role: Role, vault: String) = when (role) {
    Role.READER -> t("{name} can view {vault} now.", "name" to name, "vault" to vaultName(vault))
    Role.WRITER -> t("{name} can edit {vault} now.", "name" to name, "vault" to vaultName(vault))
    Role.OWNER -> t("{name} can manage {vault} now.", "name" to name, "vault" to vaultName(vault))
}

/** A vault's people (UI.md "Share vault"): whoever manages it adds someone at the top, and changes each member's access
 *  or removes them below. Its activity and leaving it come last. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun VaultScreen(account: String, id: String) {
    val model = LocalContext.current.model
    val v = model.vault(account, id)
    var members by remember { mutableStateOf<List<MemberInfo>>(emptyList()) }
    var renaming by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf(v?.name ?: "") }
    var removing by remember { mutableStateOf<MemberInfo?>(null) }
    var busy by remember { mutableStateOf(false) }
    // The change going on replaces the vault key: removing someone, or lowering their access.
    var lowering by remember { mutableStateOf(false) }
    var loaded by remember { mutableStateOf(false) }
    val owner = v?.role == Role.OWNER
    suspend fun load() {
        members = runCatching { model.call { it.members(account, id) } }.getOrElse { model.show(it); emptyList() }
        loaded = true
    }
    LaunchedEffect(account, id, model.vaults) { load() }
    if (v == null) { model.pop(); return }
    Screen(
        vaultName(v.name), onBack = { model.pop() },
        actions = { if (owner) TextButton(onClick = { renaming = true; name = v.name }) { Text(t("Rename")) } },
    ) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (v.shareable) AddSomeone(v, members, busy, { busy = it }) { load() }
            if (owner && v.isAccount) Text(t("This vault can’t be shared: it holds the login for your Plaintext account, with its Secret Key."), color = P.muted)
            if (busy && lowering) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp); Text(t("Replacing the vault key…"), color = P.muted)
            }
            Text(t("Members"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            Group {
                if (!loaded) Loading()
                members.forEach { mem ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(mem.username + if (mem.isMe) " " + t("(you)") else "", color = P.fg, fontWeight = FontWeight.Medium)
                                if (mem.verified && !mem.isMe) Icon(Icons.Rounded.Verified, t("Verified"), tint = P.accent, modifier = Modifier.size(16.dp))
                            }
                            val access = v.shareable && !mem.isMe
                            val until = mem.expires?.let { t("until {date}", "date" to dayText(it.toLong())) }
                            listOfNotNull(if (access) null else roleName(mem.role), until).joinToString(", ").ifEmpty { null }?.let { Text(it, color = P.muted, style = MaterialTheme.typography.bodySmall) }
                            if (!mem.verified && !mem.isMe) Text(t("Not verified yet"), color = P.warn, style = MaterialTheme.typography.bodySmall)
                            // Under the name, wrapping, so a long word in any language fits a phone.
                            if (!mem.isMe && (access || owner || !mem.verified)) FlowRow(Modifier.offset(x = (-12).dp), verticalArrangement = Arrangement.Center) {
                                if (access) RoleMenu(mem, !busy) { role ->
                                    lowering = role < mem.role
                                    busy = true
                                    model.act {
                                        try {
                                            // When it ends stays as it was, but an owner's access never does.
                                            model.call { it.shareVault(account, id, mem.username, role, if (role == Role.OWNER) null else mem.expires) }
                                            model.reload()
                                            load()
                                            model.flash(nowCan(mem.username, role, v.name))
                                        } finally { busy = false }
                                    }
                                }
                                if (!mem.verified) TextButton(onClick = { model.push(Route.Verify(account, mem.username)) }) { Text(t("Verify")) }
                                if (owner) TextButton(onClick = { removing = mem }, enabled = !busy) { Text(t("Remove"), color = P.danger) }
                            }
                        }
                    }
                }
            }
            if (v.shareable && members.size > 1) Text(t("Lowering someone’s access replaces the vault key, as removing them does."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            if (owner) Group { NavRow(t("Activity"), t("Who read it, saved or deleted items, and changed who has access")) { model.push(Route.Activity(account, id)) } }
            // Not the default vault: new items go there.
            if (!v.isDefault) TextButton(onClick = { model.askLeave(account, id) }) { Text(if (v.members.size == 1) t("Delete vault") else t("Leave vault"), color = P.danger) }
        }
    }
    if (renaming) AlertDialog(
        onDismissRequest = { renaming = false },
        title = { Text(t("Rename vault")) },
        text = { Field(t("Name"), name, { name = it }) },
        confirmButton = {
            TextButton(enabled = name.isNotBlank(), onClick = {
                renaming = false
                val n = name
                model.act("rename/$account/$id") { model.call { it.renameVault(account, id, n) }; model.reload() }
            }) { Text(t("Save")) }
        },
        dismissButton = { TextButton(onClick = { renaming = false }) { Text(t("Cancel")) } },
    )
    removing?.let { mem ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(t("Remove {name}?", "name" to mem.username)) },
            text = { Text(t("The vault gets a new key, so they can't open anything added from now on. Anything they already saw may still be on their devices.")) },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    lowering = true
                    busy = true
                    model.act {
                        try {
                            model.call { it.revoke(account, id, mem.username) }
                            model.reload()
                            load()
                            model.flash(t("Removed {name}", "name" to mem.username))
                        } finally { busy = false }
                    }
                }) { Text(t("Remove from vault"), color = P.danger) }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text(t("Cancel")) } },
        )
    }
}

/** What a member may do, as a menu that changes it. */
@Composable
private fun RoleMenu(m: MemberInfo, enabled: Boolean, onChange: (Role) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val label = t("Access for {name}", "name" to m.username)
    Box {
        TextButton(onClick = { open = true }, enabled = enabled, modifier = Modifier.semantics { contentDescription = "$label, ${roleName(m.role)}" }) {
            Text(roleName(m.role)); Icon(Icons.Rounded.ExpandMore, null, Modifier.size(18.dp))
        }
        DropdownMenu(open, { open = false }) {
            listOf(Role.READER, Role.WRITER, Role.OWNER).forEach { r ->
                DropdownMenuItem({ Text(roleName(r)) }, { open = false; if (r != m.role) onChange(r) }, trailingIcon = { if (r == m.role) Icon(Icons.Rounded.Check, null, tint = P.accent) }, modifier = Modifier.semantics { selected = r == m.role })
            }
        }
    }
}

/** The top of a vault's people: names to pick (your team, the people of your other vaults) or an exact username, then
 *  what they get. [busy]: a change to the vault is running; one at a time. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AddSomeone(v: VaultInfo, members: List<MemberInfo>, busy: Boolean, setBusy: (Boolean) -> Unit, done: suspend () -> Unit) {
    val model = LocalContext.current.model
    val (account, vault) = v.accountId to v.id
    var username by remember { mutableStateOf("") }
    var found by remember { mutableStateOf<Pair<String, Boolean>?>(null) }
    var role by remember { mutableStateOf(Role.WRITER) }
    var expiry by remember { mutableStateOf(0L) }
    var error by remember { mutableStateOf<String?>(null) }
    var sharing by remember { mutableStateOf(false) }
    var people by remember { mutableStateOf<List<uniffi.plaintext_ffi.UserData>>(emptyList()) }
    // Without them (offline, a server that lists nobody), an exact username still works.
    LaunchedEffect(account, vault, members.map { it.username }) { people = runCatching { model.call { it.peopleToAdd(account, vault) } }.getOrDefault(emptyList()) }
    val finding = "find/$account" in model.running
    fun find(u: String) {
        if (u.isEmpty()) return
        error = null
        model.track("find/$account") {
            try {
                model.call { it.fingerprint(account, u) }
                val verified = model.call { it.isVerified(account, u) }
                // The field changed meanwhile: this answer is about someone else.
                if (username.trim() == u) found = u to verified
            } catch (e: Exception) { if (username.trim() == u) { error = errorText(e); found = null } }
        }
    }
    Text(t("Add someone"), color = P.muted, style = MaterialTheme.typography.labelLarge)
    Field(t("Their username"), username, { username = it.lowercase(); found = null; error = null }, kind = Input.Username, onDone = { if (!finding) find(username.trim()) },
        trailing = {
            if (finding) CircularProgressIndicator(Modifier.padding(end = 12.dp).size(20.dp), strokeWidth = 2.dp)
            else TextButton(onClick = { find(username.trim()) }, enabled = username.isNotBlank()) { Text(t("Find")) }
        })
    val some = if (found == null) people.filter { it.username.contains(username.trim()) }.take(5) else emptyList()
    if (some.isNotEmpty()) Group {
        some.forEach { u ->
            Row(Modifier.fillMaxWidth().clickable(enabled = !finding && !busy) { username = u.username; find(u.username) }.heightIn(min = 48.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Icon(Icons.Rounded.Person, null, tint = P.muted)
                Text(u.username, color = P.fg, modifier = Modifier.weight(1f), style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr))
                if (u.verified) Icon(Icons.Rounded.Verified, t("Verified"), tint = P.accent, modifier = Modifier.size(16.dp))
            }
        }
    }
    found?.let { (u, verified) ->
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(u, color = P.fg, fontWeight = FontWeight.SemiBold, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr))
            if (verified) Icon(Icons.Rounded.Verified, t("Verified"), tint = P.accent, modifier = Modifier.size(16.dp))
            else Text(t("Not verified yet"), color = P.warn, style = MaterialTheme.typography.bodySmall)
        }
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            listOf(Role.READER, Role.WRITER, Role.OWNER).forEachIndexed { i, r ->
                SegmentedButton(role == r, { role = r; if (r == Role.OWNER) expiry = 0L }, SegmentedButtonDefaults.itemShape(i, 3)) { Text(roleName(r)) }
            }
        }
        // People who can manage a vault can't be given an expiry.
        if (role != Role.OWNER) {
            Text(t("Expires"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            ExpiryPicker(expiry) { expiry = it }
        }
        PrimaryButton(t("Share"), {
            if (!busy) {
                setBusy(true)
                sharing = true
                model.act {
                    try {
                        model.call { it.shareVault(account, vault, u, role, expiresAt(expiry)) }
                        model.reload()
                        username = ""
                        found = null
                        done()
                        model.flash(nowCan(u, role, v.name))
                    } catch (e: Exception) { error = errorText(e) } finally { sharing = false; setBusy(false) }
                }
            }
        }, busy = sharing, enabled = !busy, icon = Icons.Rounded.PersonAdd)
    }
    ErrorNote(error)
}

@Composable
fun ExpiryPicker(value: Long, options: List<Pair<Long, String>> = expiries(), onChange: (Long) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        SecondaryButton(options.firstOrNull { it.first == value }?.second ?: "", { open = true })
        DropdownMenu(open, { open = false }) {
            options.forEach { (s, label) -> DropdownMenuItem({ Text(label) }, { onChange(s); open = false }) }
        }
    }
}

/**
 * Both fingerprints in large monospace plus a QR to scan. Scanning their code checks it against the keys pinned
 * for them; "The numbers match" is the in-person comparison. Never from a link (audit finding 2).
 */
@Composable
fun VerifyScreen(account: String, username: String) {
    val model = LocalContext.current.model
    var theirs by remember { mutableStateOf<String?>(null) }
    var mine by remember { mutableStateOf<String?>(null) }
    var code by remember { mutableStateOf<String?>(null) }
    var scanning by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(account, username) {
        try {
            theirs = model.call { it.fingerprint(account, username) }
            mine = model.account(account)?.fingerprint
            code = model.call { it.myVerifyCode(account) }
        } catch (e: Exception) { error = errorText(e) }
    }
    fun verified() { model.flash(t("{name} is verified", "name" to username)); model.reload(); model.pop() }
    if (scanning) {
        Screen(t("Scan their code"), onBack = { scanning = false }, close = true) { m ->
            Column(m) {
                Scanner(t("Ask {name} to open Verify on their device.", "name" to username)) { c ->
                    scanning = false
                    model.act("verify/$account") {
                        val who = model.call { it.verifyScanned(account, c) }
                        if (who == username) verified() else { model.reload(); model.flash(t("{name} is verified", "name" to who)) }
                    }
                    null
                }
            }
        }
        return
    }
    Screen(t("Verify {name}", "name" to username), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Text(t("This makes sure your server can’t swap their key for its own. Compare the numbers in person or on a call, or scan each other’s code."), color = P.muted)
            theirs?.let {
                Text(t("{name}’s fingerprint", "name" to username), color = P.muted, style = MaterialTheme.typography.labelLarge)
                CodeBlock(it, style = MaterialTheme.typography.titleLarge.copy(textDirection = TextDirection.ContentOrLtr))
            }
            mine?.let {
                Text(t("Your fingerprint"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                CodeBlock(it, style = MaterialTheme.typography.titleMedium.copy(textDirection = TextDirection.ContentOrLtr))
            }
            code?.let {
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    QrImage(it, 200.dp, t("Your verification code"))
                    Text(t("Let {name} scan this.", "name" to username), color = P.muted)
                }
            }
            ErrorNote(error)
            PrimaryButton(t("Scan their code"), { scanning = true })
            if (theirs != null) SecondaryButton(t("The numbers match"), {
                model.act("verify/$account/$username") { model.call { it.markVerified(account, username) }; verified() }
            })
        }
    }
}

/** Send to a person (sealed to their key) or create a link, then the system share sheet. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareItemSheet(ref: ItemRef, title: String, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val model = context.model
    var mode by remember { mutableStateOf(0) }
    var to by remember { mutableStateOf("") }
    var expiry by remember { mutableStateOf(0L) }
    var linkExpiry by remember { mutableStateOf(86_400L) }
    var oneView by remember { mutableStateOf(false) }
    // What the link can show, and what the person left out of it.
    var parts by remember { mutableStateOf<List<SharePart>?>(null) }
    var leftOut by remember { mutableStateOf(emptySet<String>()) }
    LaunchedEffect(ref) { parts = model.call { it.shareParts(ref.account, ref.vault, ref.item) } }
    var link by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // Who Find found (and whether they're verified): Send goes only to them, as a typo can be someone else.
    var found by remember { mutableStateOf<Pair<String, Boolean>?>(null) }
    val finding = "find/${ref.account}" in model.running
    fun find(u: String) {
        if (u.isEmpty()) return
        error = null
        model.track("find/${ref.account}") {
            try {
                model.call { it.fingerprint(ref.account, u) } // pins their key on first sight
                val verified = model.call { it.isVerified(ref.account, u) }
                // The field changed meanwhile: this answer is about someone else.
                if (to.trim() == u) found = u to verified
            } catch (e: Exception) { if (to.trim() == u) { error = errorText(e); found = null } }
        }
    }
    ModalBottomSheet(onDismissRequest = { if (!busy && !finding) onDismiss() }, containerColor = P.bg, sheetState = heldSheetState { busy || finding }) {
        Column(Modifier.navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(t("Share {title}", "title" to title), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg)
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                SegmentedButton(mode == 0, { mode = 0 }, SegmentedButtonDefaults.itemShape(0, 2)) { Text(t("Send to a person")) }
                SegmentedButton(mode == 1, { mode = 1 }, SegmentedButtonDefaults.itemShape(1, 2)) { Text(t("Create a link")) }
            }
            if (mode == 0) {
                Text(t("It lands in their Inbox, encrypted to their key. Attachments stay in your vault."), color = P.muted)
                Field(t("Their username"), to, { to = it.lowercase(); if (found?.first != to.trim()) found = null }, kind = Input.Username, onDone = { if (!finding && found == null) find(to.trim()) },
                    trailing = {
                        if (finding) CircularProgressIndicator(Modifier.padding(end = 12.dp).size(20.dp), strokeWidth = 2.dp)
                        else TextButton(onClick = { find(to.trim()) }, enabled = to.isNotBlank() && !busy) { Text(t("Find")) }
                    })
                found?.let { (u, verified) ->
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(u, color = P.fg, fontWeight = FontWeight.SemiBold, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr))
                        if (verified) Icon(Icons.Rounded.Verified, t("Verified"), tint = P.accent, modifier = Modifier.size(16.dp))
                        else Text(t("Not verified yet"), color = P.warn, style = MaterialTheme.typography.bodySmall)
                    }
                }
                Text(t("Expires"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                ExpiryPicker(expiry) { expiry = it }
                PrimaryButton(t("Send"), {
                    val u = found?.first ?: return@PrimaryButton
                    busy = true
                    error = null
                    model.act {
                        try {
                            // Sealed to the key Find pinned.
                            model.call { it.sendItem(ref.account, ref.vault, ref.item, u, expiresAt(expiry)) }
                            model.flash(t("Sent to {name}", "name" to u))
                            onDismiss()
                        } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                    }
                }, enabled = found != null && !finding, busy = busy)
            } else if (link == null) {
                Text(t("Anyone with this link can see this item until it expires. The key is in the link itself, so the server can't read it."), color = P.muted)
                Text(t("Expires"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                ExpiryPicker(linkExpiry, listOf(3_600L to t("In an hour"), 86_400L to t("In a day"), 604_800L to t("In a week"), 2_592_000L to t("In 30 days"))) { linkExpiry = it }
                Row(verticalAlignment = Alignment.CenterVertically) { Text(t("Only one view"), Modifier.weight(1f), color = P.fg); Switch(oneView, { oneView = it }) }
                if (!parts.isNullOrEmpty()) Text(t("What the link shows"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                Column {
                    parts?.forEach { p ->
                        val on = p.id !in leftOut
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(on, role = androidx.compose.ui.semantics.Role.Checkbox) { leftOut = if (it) leftOut - p.id else leftOut + p.id }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Checkbox(on, onCheckedChange = null)
                            Text(if (p.label.isEmpty()) t("Field") else t(p.label), color = P.fg)
                        }
                    }
                }
                PrimaryButton(t("Create a link"), {
                    val ids = parts.orEmpty().map { it.id }.filter { it !in leftOut }
                    busy = true
                    error = null
                    model.act {
                        try {
                            link = model.call { it.createLink(ref.account, ref.vault, ref.item, ids, model.vault.linkPage, linkExpiry.toULong(), oneView) }
                        } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                    }
                }, enabled = parts?.let { it.isEmpty() || leftOut.size < it.size } == true, busy = busy)
                TextButton(onClick = { onDismiss(); model.push(Route.Links(ref.account)) }, enabled = !busy) { Text(t("Your share links")) }
            } else {
                Text(t("Anyone with this link can see this item until it expires."), color = P.muted)
                CodeBlock(link!!, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    SecondaryButton(t("Copy link"), { model.copy(link!!, t("Link")) }, Modifier.weight(1f))
                    PrimaryButton(t("Share…"), {
                        model.external = true
                        context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link), null))
                    }, Modifier.weight(1f))
                }
            }
            ErrorNote(error)
        }
    }
}

/** The account's own share links that still open (UI.md "Share links"): what each shows, and Delete link. */
@Composable
fun LinksScreen(account: String) {
    val model = LocalContext.current.model
    if (model.account(account) == null) { model.pop(); return }
    var links by remember { mutableStateOf<List<SharedLink>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var deleting by remember { mutableStateOf<SharedLink?>(null) }
    suspend fun load() {
        error = null
        try { links = model.call { it.links(account) } } catch (e: CancellationException) { throw e } catch (e: Exception) { error = errorText(e) }
    }
    LaunchedEffect(account) { load() }
    Screen(t("Share links"), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ErrorNote(error)
            if (error != null) SecondaryButton(t("Try again"), { model.act("links/$account") { load() } }, enabled = "links/$account" !in model.running)
            val list = links
            if (list == null) { if (error == null) Loading() }
            else if (list.isEmpty()) Text(t("No share links are open right now. To make one, open an item and choose Share."), color = P.muted)
            else {
                Text(t("Anyone who has one of these links can open it. Delete a link, and it stops opening."), color = P.muted)
                list.forEach { l ->
                    Group {
                        Column(Modifier.padding(start = 12.dp, end = 12.dp, top = 8.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(l.title?.ifEmpty { t("Untitled") } ?: t("Link without a title"), color = P.fg, fontWeight = FontWeight.SemiBold, style = LocalTextStyle.current.copy(textDirection = TextDirection.Content))
                            val shows = when {
                                l.title == null -> t("Made by an older version of Plaintext, so what it shows is unknown.")
                                l.shows.isEmpty() -> t("Shows only the title")
                                else -> t("Shows {what}", "what" to l.shows.joinToString(", ") { if (it.isEmpty()) t("Field") else t(it) })
                            }
                            Text(shows, color = P.muted, style = MaterialTheme.typography.bodySmall)
                            Text(listOfNotNull(t("Expires {date}", "date" to dateText(l.expires.toLong() * 1000)), l.viewsLeft?.let { t("{n} views left", "n" to it.coerceAtMost(Int.MAX_VALUE.toUInt()).toInt()) }).joinToString(" · "), color = P.muted, style = MaterialTheme.typography.bodySmall)
                        }
                        Row(Modifier.padding(horizontal = 4.dp)) {
                            l.url?.let { url -> TextButton(onClick = { model.copy(url, t("Link")) }) { Text(t("Copy link")) } }
                            TextButton(onClick = { deleting = l }, enabled = "link/${l.id}" !in model.running) { Text(t("Delete link"), color = P.danger) }
                        }
                    }
                }
            }
        }
    }
    deleting?.let { l ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text(t("Delete this link?")) },
            text = { Text(t("It stops opening for everyone who has it, for good.")) },
            confirmButton = {
                TextButton(onClick = {
                    deleting = null
                    model.act("link/${l.id}") {
                        // Gone from the list only once the server says so.
                        model.call { it.deleteLink(account, l.id) }
                        links = links?.filter { it.id != l.id }
                        model.flash(t("Link deleted"))
                    }
                }) { Text(t("Delete link"), color = P.danger) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text(t("Cancel")) } },
        )
    }
}
