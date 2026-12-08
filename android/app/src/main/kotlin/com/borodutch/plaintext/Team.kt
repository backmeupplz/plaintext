package com.borodutch.plaintext

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.PersonAdd
import androidx.compose.material.icons.rounded.Verified
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import uniffi.plaintext_ffi.PlaintextApp
import uniffi.plaintext_ffi.TeamState

// ---------- Teams (UI.md "Team"), as the web app's drawTeam ----------

/** How long the team pays, as its members read it (seconds since 1970). */
fun paidText(until: Long?, paid: Boolean) = when {
    until == null -> "not paid for yet"
    paid -> "paid until ${dayText(until)}"
    else -> "its payment ran out on ${dayText(until)}"
}

fun seatsText(seats: Int, asked: Int) = "$seats seat${if (seats == 1) "" else "s"} paid for" + if (asked != seats) " ($asked asked for)" else ""

/** A team's Stripe page (checkout or portal): https only, and only where paying outside Google Play is allowed ([linksOut]). */
fun payLink(url: String?, canPay: Boolean) = url?.takeIf { canPay && it.startsWith("https://") }

/** Seats: once the owner's own subscription pays, a change charges or credits their card, so it's offered only where paying is. */
fun seatsOffered(paid: Boolean, bought: Boolean, canPay: Boolean) = canPay || !(paid && bought)

/** The server's refusal to remove someone already out (they left, or another device removed them). */
fun notInTeam(e: Throwable) = Regex("aren.t in the team").containsMatchIn(e.message ?: "")

private const val LEAVING = "They keep the team's cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs."

/** Account → Team: the owner's members, seats, invites and payment; a member's team and Leave; an invitee's Join and Decline. */
@Composable
fun TeamScreen(account: String) {
    val context = LocalContext.current
    val model = context.model
    if (model.account(account) == null) { model.pop(); return }
    val canPay = remember { linksOut(context) }
    var state by remember { mutableStateOf<TeamState?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var loaded by remember { mutableStateOf(false) }
    // Which dialog is open ("make", "invite", "vault", "seats", "owner", "leave", "delete"), and for whom.
    var ask by rememberSaveable { mutableStateOf("") }
    var joining by rememberSaveable { mutableStateOf<String?>(null) }
    var removing by rememberSaveable { mutableStateOf<String?>(null) }
    var removeVaults by rememberSaveable { mutableStateOf<List<String>>(emptyList()) }
    var shareVault by rememberSaveable { mutableStateOf<String?>(null) }
    suspend fun load() {
        try {
            state = model.call { it.team(account) }
            error = null
        } catch (e: Exception) {
            if (e is CancellationException) throw e
            error = errorText(e)
        }
        loaded = true
    }
    LaunchedEffect(account) { load() }
    // The server has no teams (any more).
    if (loaded && error == null && state == null) { model.pop(); return }
    fun key(what: String) = "team/$account/$what"
    // Reloads after a refusal too: an invite cancelled or accepted meanwhile shouldn't stay on the screen.
    fun teamDo(what: String, done: String?, work: (PlaintextApp) -> Unit) = model.act(key(what)) {
        try {
            model.call(work)
            model.reload()
            done?.let(model::flash)
        } finally { load() }
    }
    fun browse(url: String) {
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
            .onFailure { model.say("No app on this phone can open the payment page. Install a web browser, then try again.") }
    }
    val v = state
    val t = v?.team
    Screen("Team", onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (!loaded) Loading()
            error?.let {
                ErrorNote(it)
                SecondaryButton("Try again", { model.track(key("load")) { load() } })
            }
            v?.invites?.forEach { i ->
                Group {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text("${i.owner}'s team ${i.name} invites you.", color = P.fg)
                        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            PrimaryButton("Join", { joining = i.team }, Modifier.weight(1f), busy = key("join/${i.team}") in model.running)
                            SecondaryButton("Decline", { teamDo("decline/${i.team}", "Declined ${i.owner}'s team ${i.name}.") { it.declineTeam(account, i.team) } }, Modifier.weight(1f))
                        }
                    }
                }
            }
            if (v != null && t == null && v.invites.isEmpty()) {
                Text("Pay for your family or team: one person pays for everyone's plan, and nobody can see anyone else's items.", color = P.muted)
                PrimaryButton("Make a team", { ask = "make" })
            }
            if (t != null && !t.isOwner) {
                Text("You're in ${t.owner}'s team ${t.name}, ${paidText(t.until?.toLong(), t.paid)}.", color = P.fg)
                // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
                payLink(t.manage, canPay)?.let { url -> Group { NavRow("Manage subscription", "At ${Uri.parse(url).host}") { browse(url) } } }
                TextButton(onClick = { ask = "leave" }, enabled = key("leave") !in model.running) { Text("Leave team", color = P.danger) }
            }
            if (t != null && t.isOwner) {
                Group {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(t.name, color = P.fg, fontWeight = FontWeight.SemiBold)
                        Text("${seatsText(t.seats.toInt(), t.asked.toInt())}, ${paidText(t.until?.toLong(), t.paid)}.", color = P.muted)
                    }
                    payLink(t.checkout, canPay)?.let { url ->
                        NavRow("Pay for ${t.asked} seat${if (t.asked == 1u) "" else "s"}", "At ${Uri.parse(url).host}") { browse(url) }
                    }
                    payLink(t.manage, canPay)?.let { url -> NavRow("Manage subscription", "At ${Uri.parse(url).host}") { browse(url) } }
                }
                if (t.until == null) Text("Once it's paid for, invite the people it pays for.", color = P.muted, style = MaterialTheme.typography.bodySmall)
                Text("Members", color = P.muted, style = MaterialTheme.typography.labelLarge)
                Group {
                    t.members.forEach { mem ->
                        val about = listOfNotNull(
                            if (mem.isMe) "you, the owner" else "joined ${dayText(mem.joined.toLong())}",
                            if (mem.isMe) null else mem.lastActive?.let { "last signed in ${dayText(it.toLong())}" } ?: "never signed in",
                            if (mem.covered) null else "No seat",
                        ).joinToString(" · ").replaceFirstChar { it.uppercase() }
                        Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(mem.username, color = P.fg, fontWeight = FontWeight.Medium)
                                    if (mem.verified) Icon(Icons.Rounded.Verified, "Verified", tint = P.accent, modifier = Modifier.size(16.dp))
                                }
                                Text(about, color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            if (!mem.verified) TextButton(onClick = { model.push(Route.Verify(account, mem.username)) }) {
                                Text("Verify", Modifier.semantics { contentDescription = "Verify ${mem.username}" })
                            }
                            if (!mem.isMe) TextButton(onClick = {
                                // The vaults to offer, before the dialog opens.
                                model.act(key("vaults/${mem.username}")) {
                                    removeVaults = model.call { it.teamVaults(account, mem.username) }
                                    removing = mem.username
                                }
                            }, enabled = key("vaults/${mem.username}") !in model.running) {
                                Text("Remove", Modifier.semantics { contentDescription = "Remove ${mem.username}" }, color = P.danger)
                            }
                        }
                    }
                    t.invited.forEach { u ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(u, color = P.fg, fontWeight = FontWeight.Medium)
                                Text("Invited", color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            TextButton(onClick = { teamDo("uninvite/$u", "$u isn't invited any more.") { it.teamUninvite(account, u) } }, enabled = key("uninvite/$u") !in model.running) { Text("Cancel invite") }
                        }
                    }
                }
                PrimaryButton("Invite", { ask = "invite" }, icon = Icons.Rounded.PersonAdd)
                SecondaryButton("Team vault", { ask = "vault" })
                if (seatsOffered(t.paid, t.bought, canPay)) SecondaryButton("Seats", { ask = "seats" })
                if (t.members.any { !it.isMe }) SecondaryButton("Hand over", { ask = "owner" })
                TextButton(onClick = { ask = "delete" }, enabled = key("delete") !in model.running) { Text("Delete team", color = P.danger) }
            }
        }
    }

    val close = { ask = "" }
    v?.invites?.firstOrNull { it.team == joining }?.let { i ->
        val id = i.team
        AlertDialog(
            onDismissRequest = { joining = null },
            title = { Text("Join ${i.owner}'s team ${i.name}?") },
            text = { Text("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.") },
            confirmButton = {
                TextButton(onClick = {
                    joining = null
                    // It syncs, so the plan on Account shows the team's.
                    teamDo("join/$id", "You're in ${i.owner}'s team ${i.name} now.") { it.joinTeam(account, id) }
                }) { Text("Join") }
            },
            dismissButton = { TextButton(onClick = { joining = null }) { Text("Cancel") } },
        )
    }
    removing?.let { u ->
        RemoveFromTeamDialog(account, u, removeVaults, onRemoved = { model.track(key("load")) { load() } }) { removing = null }
    }
    shareVault?.let { ShareVaultSheet(account, it) { shareVault = null } }
    when (ask) {
        "make" -> {
            var name by rememberSaveable { mutableStateOf("") }
            var seats by rememberSaveable { mutableStateOf("2") }
            val n = seats.toIntOrNull()?.takeIf { it in 1..100_000 }
            TeamForm("Make a team", "Make team", name.isNotBlank() && n != null, close, {
                model.call { it.createTeam(account, name.trim(), n!!.toUInt()) }
                load()
            }) {
                Text("For your family or team. You pay for everyone's plan, and nobody can see anyone else's items.", color = P.muted)
                Field("Name", name, { name = it.take(64) })
                Field("People", seats, { seats = it.filter(Char::isDigit).take(6) }, kind = Input.Number,
                    note = "You count as one." + if (canPay) " On Plaintext Cloud each costs \$0.99 a month or \$3.49 a year." else "")
            }
        }
        "invite" -> {
            var name by rememberSaveable { mutableStateOf("") }
            var link by remember { mutableStateOf<String?>(null) }
            var linkError by remember { mutableStateOf<String?>(null) }
            TeamForm("Invite to your team", "Invite", name.isNotBlank(), close, {
                val u = name.trim().lowercase()
                model.call { it.teamInvite(account, u) }
                model.flash("Invited $u.")
                load()
            }) {
                Field("Username", name, { name = it.lowercase() }, kind = Input.Username, note = "They join from Team in their own Plaintext.")
                val l = link
                if (l == null) {
                    // Its error shows here: the banner is behind the dialog.
                    TextButton(onClick = {
                        model.act(key("link")) {
                            linkError = null
                            try { link = model.call { it.teamInviteLink(account) } } catch (e: Exception) {
                                if (e is CancellationException) throw e
                                linkError = errorText(e)
                            }
                        }
                    }, enabled = key("link") !in model.running) {
                        Text("Make an invite link instead")
                    }
                    ErrorNote(linkError)
                } else {
                    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        QrImage(l, 200.dp, "Invite code")
                        CodeBlock(l, style = MaterialTheme.typography.bodySmall)
                        SecondaryButton("Copy invite", { model.copy(l, "Invite") })
                        SecondaryButton("Share invite", {
                            model.external = true
                            context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, l), null))
                        })
                        Text("It works once, for 7 days, for someone new to Plaintext: signing up with it invites them to your team, and verifies the two of you to each other.", color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
        "vault" -> {
            var name by rememberSaveable { mutableStateOf("") }
            TeamForm("New team vault", "Create", name.isNotBlank(), close, {
                val id = model.call { it.createVault(account, name.trim()) }
                model.reload()
                // Then its Share sheet, to add members with a role.
                shareVault = id
            }) { Field("Name", name, { name = it }) }
        }
        "seats" -> if (t != null) {
            val min = maxOf(1, t.members.size)
            var seats by rememberSaveable { mutableStateOf(maxOf(t.asked, t.seats).toString()) }
            val n = seats.toIntOrNull()?.takeIf { it in min..100_000 }
            TeamForm("Seats", "Save", n != null, close, {
                model.call { it.setTeamSeats(account, n!!.toUInt()) }
                load()
            }) {
                Field("People", seats, { seats = it.filter(Char::isDigit).take(6) }, kind = Input.Number, note =
                    if (t.paid && t.bought) "Your card is charged or credited the difference right away. Remove someone first to go below the people in it."
                    else if (canPay) "What paying for the team buys. Remove someone first to go below the people in it."
                    else "Remove someone first to go below the people in it.")
            }
        }
        "owner" -> if (t != null) {
            val others = t.members.filter { !it.isMe }
            var pick by rememberSaveable { mutableStateOf(others.firstOrNull()?.username ?: "") }
            TeamForm("Hand over the team", "Hand over", others.any { it.username == pick }, close, {
                model.call { it.setTeamOwner(account, pick) }
                model.flash("$pick owns the team now.")
                load()
            }) {
                Group { ChoiceRow("New owner", others.indexOfFirst { it.username == pick }, others.mapIndexed { i, o -> i to o.username }) { pick = others[it].username } }
                Text("They manage it from then on." + if (t.bought) " Its subscription keeps billing your card until they subscribe themselves, and it's cancelled then." else "", color = P.muted, style = MaterialTheme.typography.bodySmall)
            }
        }
        "leave" -> if (t != null) AlertDialog(
            onDismissRequest = close,
            title = { Text("Leave ${t.owner}'s team ${t.name}?") },
            text = {
                Text("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours." +
                    if (t.bought) " Your subscription for it is cancelled, so it runs out unless its owner subscribes." else "")
            },
            confirmButton = { TextButton(onClick = { close(); teamDo("leave", "You've left ${t.name}.") { it.leaveTeam(account) } }) { Text("Leave team", color = P.danger) } },
            dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
        )
        "delete" -> if (t != null) AlertDialog(
            onDismissRequest = close,
            title = { Text("Delete ${t.name}?") },
            text = { Text("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change.") },
            confirmButton = { TextButton(onClick = { close(); teamDo("delete", "${t.name} is deleted.") { it.deleteTeam(account) } }) { Text("Delete team", color = P.danger) } },
            dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
        )
    }
}

/** A dialog with a form, as the web app's formSheet: [go] runs [work] and closes it, or shows why not. */
@Composable
private fun TeamForm(title: String, go: String, enabled: Boolean, onDismiss: () -> Unit, work: suspend () -> Unit, content: @Composable () -> Unit) {
    val model = LocalContext.current.model
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        // Not while it runs: its error would have nowhere to show.
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                content()
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = enabled && !busy, onClick = {
                busy = true
                error = null
                model.act {
                    try {
                        work()
                        onDismiss()
                    } catch (e: Exception) {
                        if (e is CancellationException) throw e
                        error = errorText(e)
                    } finally { busy = false }
                }
            }) { if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(go) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Cancel") } },
    )
}

/**
 * Remove someone from the team and, if you like, from the vaults you own that list them (each gets a new key, as the
 * vault's Members do). What's still to do survives a failed try: the team isn't asked twice, and each vault only once.
 */
@Composable
private fun RemoveFromTeamDialog(account: String, username: String, vaults: List<String>, onRemoved: () -> Unit, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    var removed by rememberSaveable(username) { mutableStateOf(false) }
    var left by rememberSaveable(username) { mutableStateOf(vaults) }
    var also by rememberSaveable(username) { mutableStateOf(true) }
    var busy by remember { mutableStateOf(false) }
    var error by rememberSaveable(username) { mutableStateOf<String?>(null) }
    fun names(ids: List<String>) = ids.joinToString { id -> model.vault(account, id)?.name?.ifEmpty { null } ?: "Unnamed vault" }
    fun remove() {
        busy = true
        error = null
        model.act {
            try {
                if (!removed) {
                    // Out already (they left, or another device removed them): the vaults are what's left.
                    try { model.call { it.removeTeamMember(account, username) } } catch (e: Exception) { if (!notInTeam(e)) throw e }
                    removed = true
                    onRemoved()
                }
                if (!also || left.isEmpty()) {
                    model.flash("$username is out of your team.")
                    onDismiss()
                    return@act
                }
                try {
                    while (left.isNotEmpty()) {
                        val vault = left.first()
                        model.call { it.revoke(account, vault, username) }
                        left = left.drop(1)
                    }
                } catch (e: Exception) {
                    if (e is CancellationException) throw e
                    error = "$username is out of your team, but still in ${names(left)}: ${errorText(e)}"
                    return@act
                } finally { model.reload() }
                model.flash("$username is out of your team and its vaults.")
                onDismiss()
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                error = errorText(e)
            } finally { busy = false }
        }
    }
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Remove $username?") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(LEAVING)
                if (left.isNotEmpty()) SwitchRow("Also remove them from ${names(left)} (each gets a new key)", also, enabled = !busy) { also = it }
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy, onClick = ::remove) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text("Remove", color = P.danger)
            }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Cancel") } },
    )
}
