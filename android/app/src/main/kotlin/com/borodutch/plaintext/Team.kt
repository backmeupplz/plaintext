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
import androidx.compose.material3.LocalTextStyle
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
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import uniffi.plaintext_ffi.PlaintextApp
import uniffi.plaintext_ffi.TeamState

// ---------- Teams (UI.md "Team"), as the web app's drawTeam ----------

/** The seats a team pays for, and those asked for when that differs. */
fun seatsText(seats: Int, asked: Int) = t("{n} seats paid for", "n" to seats) + if (asked != seats) " " + t("({count} asked for)", "count" to asked) else ""

/** A team's Stripe page (checkout or portal): https only, and only where paying outside Google Play is allowed ([linksOut]). */
fun payLink(url: String?, canPay: Boolean) = url?.takeIf { canPay && it.startsWith("https://") }

/** Seats: once the owner's own subscription pays, a change charges or credits their card, so it's offered only where paying is. */
fun seatsOffered(paid: Boolean, bought: Boolean, canPay: Boolean) = canPay || !(paid && bought)

/** The server's refusal to remove someone already out (they left, or another device removed them). */
fun notInTeam(e: Throwable) = Regex("aren.t in the team").containsMatchIn(e.message ?: "")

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
            .onFailure { model.say(t("No app on this phone can open the payment page. Install a web browser, then try again.")) }
    }
    val v = state
    val team = v?.team
    Screen(t("Team"), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (!loaded) Loading()
            error?.let {
                ErrorNote(it)
                SecondaryButton(t("Try again"), { model.track(key("load")) { load() } })
            }
            v?.invites?.forEach { i ->
                Group {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(t("{owner}’s team {team} invites you.", "owner" to i.owner, "team" to i.name), color = P.fg)
                        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            PrimaryButton(t("Join"), { joining = i.team }, Modifier.weight(1f), busy = key("join/${i.team}") in model.running)
                            SecondaryButton(t("Decline"), { teamDo("decline/${i.team}", t("Declined {owner}’s team {team}.", "owner" to i.owner, "team" to i.name)) { it.declineTeam(account, i.team) } }, Modifier.weight(1f))
                        }
                    }
                }
            }
            if (v != null && team == null && v.invites.isEmpty()) {
                Text(t("Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items."), color = P.muted)
                PrimaryButton(t("Make a team"), { ask = "make" })
            }
            if (team != null && !team.isOwner) {
                val paid = arrayOf("owner" to team.owner, "team" to team.name, "date" to team.until?.let { dayText(it.toLong()) })
                Text(when {
                    team.until == null -> t("You’re in {owner}’s team {team}, not paid for yet.", *paid)
                    team.paid -> t("You’re in {owner}’s team {team}, paid until {date}.", *paid)
                    else -> t("You’re in {owner}’s team {team}, its payment ran out on {date}.", *paid)
                }, color = P.fg)
                // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
                payLink(team.manage, canPay)?.let { url -> Group { NavRow(t("Manage subscription"), t("At {host}", "host" to Uri.parse(url).host)) { browse(url) } } }
                TextButton(onClick = { ask = "leave" }, enabled = key("leave") !in model.running) { Text(t("Leave team"), color = P.danger) }
            }
            if (team != null && team.isOwner) {
                Group {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(team.name, color = P.fg, fontWeight = FontWeight.SemiBold)
                        val paid = arrayOf("seats" to seatsText(team.seats.toInt(), team.asked.toInt()), "date" to team.until?.let { dayText(it.toLong()) })
                        Text(when {
                            team.until == null -> t("{seats}, not paid for yet.", *paid)
                            team.paid -> t("{seats}, paid until {date}.", *paid)
                            else -> t("{seats}, its payment ran out on {date}.", *paid)
                        }, color = P.muted)
                    }
                    payLink(team.checkout, canPay)?.let { url ->
                        NavRow(t("Pay for {n} seats", "n" to team.asked.toInt()), t("At {host}", "host" to Uri.parse(url).host)) { browse(url) }
                    }
                    payLink(team.manage, canPay)?.let { url -> NavRow(t("Manage subscription"), t("At {host}", "host" to Uri.parse(url).host)) { browse(url) } }
                }
                if (team.until == null) Text(t("Once it’s paid for, invite the people it pays for."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                Text(t("Members"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                Group {
                    team.members.forEach { mem ->
                        val about = listOfNotNull(
                            if (mem.isMe) t("you, the owner") else t("joined {date}", "date" to dayText(mem.joined.toLong())),
                            if (mem.isMe) null else mem.lastActive?.let { t("last signed in {date}", "date" to dayText(it.toLong())) } ?: t("never signed in"),
                            if (mem.covered) null else t("No seat"),
                        ).joinToString(" · ").replaceFirstChar { it.uppercase() }
                        Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(mem.username, color = P.fg, fontWeight = FontWeight.Medium, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr))
                                    if (mem.verified) Icon(Icons.Rounded.Verified, t("Verified"), tint = P.accent, modifier = Modifier.size(16.dp))
                                }
                                Text(about, color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            if (!mem.verified) TextButton(onClick = { model.push(Route.Verify(account, mem.username)) }) {
                                Text(t("Verify"), Modifier.semantics { contentDescription = t("Verify {name}", "name" to mem.username) })
                            }
                            if (!mem.isMe) TextButton(onClick = {
                                // The vaults to offer, before the dialog opens.
                                model.act(key("vaults/${mem.username}")) {
                                    removeVaults = model.call { it.teamVaults(account, mem.username) }
                                    removing = mem.username
                                }
                            }, enabled = key("vaults/${mem.username}") !in model.running) {
                                Text(t("Remove"), Modifier.semantics { contentDescription = t("Remove {name}", "name" to mem.username) }, color = P.danger)
                            }
                        }
                    }
                    team.invited.forEach { u ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(u, color = P.fg, fontWeight = FontWeight.Medium, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr))
                                Text(t("Invited"), color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            TextButton(onClick = { teamDo("uninvite/$u", t("{name} isn’t invited any more.", "name" to u)) { it.teamUninvite(account, u) } }, enabled = key("uninvite/$u") !in model.running) { Text(t("Cancel invite")) }
                        }
                    }
                }
                PrimaryButton(t("Invite"), { ask = "invite" }, icon = Icons.Rounded.PersonAdd)
                SecondaryButton(t("Team vault"), { ask = "vault" })
                if (seatsOffered(team.paid, team.bought, canPay)) SecondaryButton(t("Seats"), { ask = "seats" })
                if (team.members.any { !it.isMe }) SecondaryButton(t("Hand over"), { ask = "owner" })
                TextButton(onClick = { ask = "delete" }, enabled = key("delete") !in model.running) { Text(t("Delete team"), color = P.danger) }
            }
        }
    }

    val close = { ask = "" }
    v?.invites?.firstOrNull { it.team == joining }?.let { i ->
        val id = i.team
        AlertDialog(
            onDismissRequest = { joining = null },
            title = { Text(t("Join {owner}'s team {team}?", "owner" to i.owner, "team" to i.name)) },
            text = { Text(t("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.")) },
            confirmButton = {
                TextButton(onClick = {
                    joining = null
                    // It syncs, so the plan on Account shows the team's.
                    teamDo("join/$id", t("You’re in {owner}’s team {team} now.", "owner" to i.owner, "team" to i.name)) { it.joinTeam(account, id) }
                }) { Text(t("Join")) }
            },
            dismissButton = { TextButton(onClick = { joining = null }) { Text(t("Cancel")) } },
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
            TeamForm(t("Make a team"), t("Make team"), name.isNotBlank() && n != null, close, {
                model.call { it.createTeam(account, name.trim(), n!!.toUInt()) }
                load()
            }) {
                Text(t("For your family or team. You pay for everyone’s plan, and nobody can see anyone else’s items."), color = P.muted)
                Field(t("Name"), name, { name = it.take(64) })
                Field(t("People"), seats, { seats = it.filter(Char::isDigit).take(6) }, kind = Input.Number,
                    note = if (canPay) t("You count as one. On Plaintext Cloud each costs \$0.99 a month or \$3.49 a year.") else t("You count as one."))
            }
        }
        "invite" -> {
            var name by rememberSaveable { mutableStateOf("") }
            var link by remember { mutableStateOf<String?>(null) }
            var linkError by remember { mutableStateOf<String?>(null) }
            TeamForm(t("Invite to your team"), t("Invite"), name.isNotBlank(), close, {
                val u = name.trim().lowercase()
                model.call { it.teamInvite(account, u) }
                model.flash(t("Invited {name}.", "name" to u))
                load()
            }) {
                Field(t("Username"), name, { name = it.lowercase() }, kind = Input.Username, note = t("They join from Team in their own Plaintext."))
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
                        Text(t("Make an invite link instead"))
                    }
                    ErrorNote(linkError)
                } else {
                    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        QrImage(l, 200.dp, t("Invite code"))
                        CodeBlock(l, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
                        SecondaryButton(t("Copy invite"), { model.copy(l, t("Invite")) })
                        SecondaryButton(t("Share invite"), {
                            model.external = true
                            context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, l), null))
                        })
                        Text(t("It works once, for 7 days, for someone new to Plaintext: signing up with it invites them to your team, and verifies the two of you to each other."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
        "vault" -> {
            var name by rememberSaveable { mutableStateOf("") }
            TeamForm(t("New team vault"), t("Create"), name.isNotBlank(), close, {
                val id = model.call { it.createVault(account, name.trim()) }
                model.reload()
                // Then its Share sheet, to add members with a role.
                shareVault = id
            }) { Field(t("Name"), name, { name = it }) }
        }
        "seats" -> if (team != null) {
            val min = maxOf(1, team.members.size)
            var seats by rememberSaveable { mutableStateOf(maxOf(team.asked, team.seats).toString()) }
            val n = seats.toIntOrNull()?.takeIf { it in min..100_000 }
            TeamForm(t("Seats"), t("Save"), n != null, close, {
                model.call { it.setTeamSeats(account, n!!.toUInt()) }
                load()
            }) {
                Field(t("People"), seats, { seats = it.filter(Char::isDigit).take(6) }, kind = Input.Number, note =
                    if (team.paid && team.bought) t("Your card is charged or credited the difference right away. Remove someone first to go below the people in it.")
                    else if (canPay) t("What paying for the team buys. Remove someone first to go below the people in it.")
                    else t("Remove someone first to go below the people in it."))
            }
        }
        "owner" -> if (team != null) {
            val others = team.members.filter { !it.isMe }
            var pick by rememberSaveable { mutableStateOf(others.firstOrNull()?.username ?: "") }
            TeamForm(t("Hand over the team"), t("Hand over"), others.any { it.username == pick }, close, {
                model.call { it.setTeamOwner(account, pick) }
                model.flash(t("{name} owns the team now.", "name" to pick))
                load()
            }) {
                Group { ChoiceRow(t("New owner"), others.indexOfFirst { it.username == pick }, others.mapIndexed { i, o -> i to o.username }) { pick = others[it].username } }
                Text(t("They manage it from then on.") + if (team.bought) " " + t("Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.") else "", color = P.muted, style = MaterialTheme.typography.bodySmall)
            }
        }
        "leave" -> if (team != null) AlertDialog(
            onDismissRequest = close,
            title = { Text(t("Leave {owner}'s team {team}?", "owner" to team.owner, "team" to team.name)) },
            text = {
                Text(t("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.") +
                    if (team.bought) " " + t("Your subscription for it is cancelled, so it runs out unless its owner subscribes.") else "")
            },
            confirmButton = { TextButton(onClick = { close(); teamDo("leave", t("You’ve left {team}.", "team" to team.name)) { it.leaveTeam(account) } }) { Text(t("Leave team"), color = P.danger) } },
            dismissButton = { TextButton(onClick = close) { Text(t("Cancel")) } },
        )
        "delete" -> if (team != null) AlertDialog(
            onDismissRequest = close,
            title = { Text(t("Delete {team}?", "team" to team.name)) },
            text = { Text(t("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change.")) },
            confirmButton = { TextButton(onClick = { close(); teamDo("delete", t("{team} is deleted.", "team" to team.name)) { it.deleteTeam(account) } }) { Text(t("Delete team"), color = P.danger) } },
            dismissButton = { TextButton(onClick = close) { Text(t("Cancel")) } },
        )
    }
}

/** A dialog with a form, as the web app's formSheet: [go] runs [work] and closes it, or shows why not. */
@Composable
private fun TeamForm(title: String, go: String, enabled: Boolean, onDismiss: () -> Unit, work: suspend () -> Unit, content: @Composable () -> Unit) {
    val model = LocalContext.current.model
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    HoldLinks(busy)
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
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(t("Cancel")) } },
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
    fun names(ids: List<String>) = ids.joinToString { id -> model.vault(account, id)?.name?.ifEmpty { null }?.let(::vaultName) ?: t("Unnamed vault") }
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
                    model.flash(t("{name} is out of your team.", "name" to username))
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
                    error = t("{name} is out of your team, but still in {vaults}: {error}", "name" to username, "vaults" to names(left), "error" to errorText(e))
                    return@act
                } finally { model.reload() }
                model.flash(t("{name} is out of your team and its vaults.", "name" to username))
                onDismiss()
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                error = errorText(e)
            } finally { busy = false }
        }
    }
    HoldLinks(busy)
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(t("Remove {name}?", "name" to username)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(t("They keep the team’s cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs."))
                if (left.isNotEmpty()) SwitchRow(t("Also remove them from {vaults} (each gets a new key)", "vaults" to names(left)), also, enabled = !busy) { also = it }
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy, onClick = ::remove) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(t("Remove"), color = P.danger)
            }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(t("Cancel")) } },
    )
}
