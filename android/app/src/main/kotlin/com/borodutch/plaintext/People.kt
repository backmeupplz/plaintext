package com.borodutch.plaintext

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PersonAdd
import androidx.compose.material.icons.rounded.Verified
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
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
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import uniffi.plaintext_ffi.OpenLink
import uniffi.plaintext_ffi.PeoplePage
import uniffi.plaintext_ffi.PersonGroup
import uniffi.plaintext_ffi.PersonRow
import uniffi.plaintext_ffi.PersonVault
import uniffi.plaintext_ffi.PlaintextApp
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.Seat
import uniffi.plaintext_ffi.TeamState
import uniffi.plaintext_ffi.VaultPick

// ---------- People (UI.md "People"), as the web app's peoplePage ----------

/** The seats a team pays for, and those asked for when that differs. */
fun seatsText(seats: Int, asked: Int) = t("{n} seats paid for", "n" to seats) + if (asked != seats) " " + t("({count} asked for)", "count" to asked) else ""

/** A team's Stripe page (checkout or portal): https only, and only where paying outside Google Play is allowed ([linksOut]). */
fun payLink(url: String?, canPay: Boolean) = url?.takeIf { canPay && it.startsWith("https://") }

/** Seats: once the owner's own subscription pays, a change charges or credits their card, so it's offered only where paying is. */
fun seatsOffered(paid: Boolean, bought: Boolean, canPay: Boolean) = canPay || !(paid && bought)

/** The seat Add people may give here: buying one is only for where paying is. */
fun seatHere(seat: Seat, canPay: Boolean) = if (seat == Seat.BUY && !canPay) Seat.FULL else seat

/** The server's refusal to remove someone already out (they left, or another device removed them). */
fun notInTeam(e: Throwable) = Regex("aren.t in the team").containsMatchIn(e.message ?: "")

/** What someone is, in a line: on their page ([full]) with where they stand, which the list's headings say, and in the
 *  list with how many vaults they're in. */
fun aboutPerson(p: PersonRow, full: Boolean): String {
    val m = p.member
    val vaults = p.vaults.count { it.role != null }
    return listOfNotNull(
        if (p.isAgent) t("agent of {name}", "name" to (p.owner ?: "")) else null,
        if (p.admin) t("admin") else null,
        if (full && p.disabled) t("disabled") else null,
        if (full && p.group == PersonGroup.INVITED) t("Invited") else null,
        if (full && m != null) t("joined {date}", "date" to dayText(m.joined.toLong())) else null,
        if (m != null) m.lastActive?.let { t("last signed in {date}", "date" to dayText(it.toLong())) } ?: t("never signed in") else null,
        if (m?.covered == false) t("No seat") else null,
        if (!full && !p.isAgent && vaults > 0) t("{n} vaults", "n" to vaults) else null,
    ).joinToString(" · ").replaceFirstChar { it.uppercase() }
}

/** What an invite link nobody has used gives, in a line: until when it works, a seat in [team], and the vaults. */
fun aboutLink(l: OpenLink, team: String?) = listOfNotNull(
    t("until {date}", "date" to dayText(l.expires.toLong())),
    if (l.team && team != null) t("a seat in {team}", "team" to team) else null,
    l.vaults.joinToString(", ") { vaultName(it) }.ifEmpty { null },
).joinToString(" · ").replaceFirstChar { it.uppercase() }

/** One change at a time on an account's People pages. */
private val Route.People.key get() = "people/$account"

/** Read as the page opens and after each change made here, never by a sync. */
private suspend fun Model.readPeople(r: Route.People) {
    val n = ++r.reads
    // An older read that ends later doesn't undo what a newer one shows.
    try {
        val page = call { it.peoplePage(r.account) }
        if (n == r.reads) { r.page = page; r.error = null }
    } catch (e: Exception) {
        if (e is CancellationException) throw e
        if (n == r.reads) r.error = errorText(e)
    }
}

/** Runs one change, says [done] and reads the page again: after a refusal too, as an invite cancelled or accepted
 *  meanwhile shouldn't stay on it. [answered]: the team whose invite this answers, off the Inbox then too. */
private fun Model.peopleDo(r: Route.People, done: String?, answered: String? = null, work: (PlaintextApp) -> Unit) = act(r.key) {
    try {
        call(work)
        answered?.let { dropInbox(r.account, it) }
        reload()
        done?.let(::flash)
    } catch (x: Exception) {
        // Refused, the invite may be gone: the sync finds out.
        if (answered != null) syncAll()
        throw x
    } finally { readPeople(r) }
}

private fun browse(context: Context, url: String) {
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
        .onFailure { context.model.say(t("No app on this phone can open the payment page. Install a web browser, then try again.")) }
}

/** What the People page and a person's page share: what was read last shows at once, while it's read again. */
@Composable
private fun PeopleFrame(r: Route.People, title: String, scroll: ScrollState, content: @Composable ColumnScope.(PeoplePage) -> Unit) {
    val model = LocalContext.current.model
    if (model.account(r.account) == null) { model.pop(); return }
    LaunchedEffect(r.account) { model.readPeople(r) }
    Screen(title, onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(scroll).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (r.page == null && r.error == null) Loading()
            r.error?.let {
                ErrorNote(it)
                SecondaryButton(t("Try again"), { model.track(r.key) { model.readPeople(r) } }, enabled = r.key !in model.running)
            }
            r.page?.let { content(it) }
        }
    }
}

@Composable
private fun Heading(text: String) = Text(text, color = P.muted, style = MaterialTheme.typography.labelLarge)

/** An account's People page: its team and payment, then everyone it has to do with. */
@Composable
fun PeopleScreen(r: Route.People) {
    val context = LocalContext.current
    val model = context.model
    val account = r.account
    val canPay = remember { linksOut(context) }
    // Which dialog is open ("add", "make", "seats", "leave", "delete"), and the team being joined.
    var ask by rememberSaveable { mutableStateOf("") }
    var joining by rememberSaveable { mutableStateOf<String?>(null) }
    // The invite link being taken back.
    var taking by rememberSaveable { mutableStateOf<String?>(null) }
    val busy = r.key in model.running
    PeopleFrame(r, t("People"), r.scroll) { page ->
        if (model.accounts.size > 1) model.known(account)?.let { Heading(accountLabel(it.server, it.username)) }
        PrimaryButton(t("Add people"), { ask = "add" }, icon = Icons.Rounded.PersonAdd)
        page.teams?.let { TeamPart(r, it, canPay, { joining = it }) { ask = it } }
        PersonGroup.entries.forEach { group ->
            val people = page.people.filter { it.group == group }
            val links = if (group == PersonGroup.INVITED) page.links else emptyList()
            if (people.isEmpty() && links.isEmpty()) return@forEach
            when (group) {
                PersonGroup.TEAM -> t("In your team")
                PersonGroup.INVITED -> t("Invited")
                PersonGroup.OTHER -> if (page.teams != null) t("Other people") else null
                PersonGroup.DISABLED -> t("Disabled")
            }?.let { Heading(it) }
            Group {
                people.forEach { p -> PersonLine(p) { model.push(Route.Person(r, p.username)) } }
                links.forEach { l -> LinkLine(l, page.teams?.team?.name, busy) { taking = l.id } }
            }
        }
        if (page.people.isEmpty() && page.links.isEmpty()) Text(t("Nobody here yet. Add people to share your vaults with them."), color = P.muted)
        if (page.teams?.team?.isOwner == true) TextButton(onClick = { ask = "delete" }, enabled = !busy) { Text(t("Delete team"), color = P.danger) }
    }

    val close = { ask = "" }
    val page = r.page ?: return
    val team = page.teams?.team
    page.teams?.invites?.firstOrNull { it.team == joining }?.let { i ->
        Confirm(
            t("Join {owner}'s team {team}?", "owner" to i.owner, "team" to i.name),
            t("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it."),
            t("Join"), { joining = null }, danger = false,
        // It syncs, so the plan on Account shows the team's.
        ) { model.peopleDo(r, t("You’re in {owner}’s team {team} now.", "owner" to i.owner, "team" to i.name), i.team) { it.joinTeam(account, i.team) } }
    }
    page.links.firstOrNull { it.id == taking }?.let { l ->
        Confirm(t("Take this invite link back?"), t("Nobody can sign up with it any more."), t("Take back"), { taking = null }) {
            model.peopleDo(r, t("Took the invite link back.")) { it.takeBackInvite(account, l.id) }
        }
    }
    when (ask) {
        "add" -> AddPeople(r, page, null, close)
        "make" -> {
            var name by rememberSaveable { mutableStateOf("") }
            var seats by rememberSaveable { mutableStateOf("2") }
            val n = seats.toIntOrNull()?.takeIf { it in 1..100_000 }
            TeamForm(t("Make a team"), t("Make team"), name.isNotBlank() && n != null, close, {
                model.call { it.createTeam(account, name.trim(), n!!.toUInt()) }
                model.readPeople(r)
            }) {
                Text(t("For your family or team. You pay for everyone’s plan, and nobody can see anyone else’s items."), color = P.muted)
                Field(t("Name"), name, { name = it.take(64) })
                Field(t("People"), seats, { seats = it.filter(Char::isDigit).take(6) }, kind = Input.Number,
                    note = if (canPay) t("You count as one. On Plaintext Cloud each costs \$0.99 a month or \$3.49 a year.") else t("You count as one."))
            }
        }
        "seats" -> if (team != null) {
            val min = maxOf(1, team.members.size)
            var seats by rememberSaveable { mutableStateOf(maxOf(team.asked, team.seats).toString()) }
            val n = seats.toIntOrNull()?.takeIf { it in min..100_000 }
            TeamForm(t("Seats"), t("Save"), n != null, close, {
                model.call { it.setTeamSeats(account, n!!.toUInt()) }
                model.readPeople(r)
            }) {
                Field(t("People"), seats, { seats = it.filter(Char::isDigit).take(6) }, kind = Input.Number, note =
                    if (team.paid && team.bought) t("Your card is charged or credited the difference right away. Remove someone first to go below the people in it.")
                    else if (canPay) t("What paying for the team buys. Remove someone first to go below the people in it.")
                    else t("Remove someone first to go below the people in it."))
            }
        }
        "leave" -> if (team != null) Confirm(
            t("Leave {owner}'s team {team}?", "owner" to team.owner, "team" to team.name),
            t("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.") +
                if (team.bought) " " + t("Your subscription for it is cancelled, so it runs out unless its owner subscribes.") else "",
            t("Leave team"), close,
        ) { model.peopleDo(r, t("You’ve left {team}.", "team" to team.name)) { it.leaveTeam(account) } }
        "delete" -> if (team != null) Confirm(
            t("Delete {team}?", "team" to team.name),
            t("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change."),
            t("Delete team"), close,
        ) { model.peopleDo(r, t("{team} is deleted.", "team" to team.name)) { it.deleteTeam(account) } }
    }
}

/** Someone in the list. Opens their page. */
@Composable
private fun PersonLine(p: PersonRow, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 56.dp).padding(horizontal = 12.dp),
    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
) {
    Icon(if (p.isAgent) Icons.Rounded.Memory else Icons.Rounded.Person, null, tint = P.accent)
    Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(p.username, color = if (p.disabled) P.muted else P.fg, fontWeight = FontWeight.Medium, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr), modifier = Modifier.weight(1f, fill = false))
            if (p.verified && !p.isAgent && !p.disabled) Icon(Icons.Rounded.Verified, t("Verified"), tint = P.accent, modifier = Modifier.size(16.dp))
        }
        aboutPerson(p, false).ifEmpty { null }?.let { Text(it, color = P.muted, style = MaterialTheme.typography.bodySmall) }
        if (!p.verified && !p.isAgent && !p.disabled) Text(t("Not verified yet"), color = P.warn, style = MaterialTheme.typography.bodySmall)
    }
    Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, null, tint = P.muted)
}

/** An invite link nobody has used yet, with *Copy link* and *Take back*. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LinkLine(l: OpenLink, team: String?, busy: Boolean, takeBack: () -> Unit) {
    val model = LocalContext.current.model
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 8.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Icon(Icons.Rounded.Link, null, tint = P.accent, modifier = Modifier.padding(top = 4.dp))
        Column(Modifier.weight(1f)) {
            val about = aboutLink(l, team)
            Text(t("Invite link"), color = P.fg, fontWeight = FontWeight.Medium)
            Text(about, color = P.muted, style = MaterialTheme.typography.bodySmall)
            // The words line up with the text above.
            FlowRow(Modifier.offset(x = (-12).dp)) {
                l.link?.let { link -> TextButton(onClick = { model.copy(link, t("Invite")) }, Modifier.semantics { stateDescription = about }) { Text(t("Copy link")) } }
                TextButton(onClick = takeBack, Modifier.semantics { stateDescription = about }, enabled = !busy) { Text(t("Take back"), color = P.danger) }
            }
        }
    }
}

/** The team, its seats and payment, on top of People: the owner's; a member's team and Leave; an invitee's Join and Decline. */
@Composable
private fun TeamPart(r: Route.People, v: TeamState, canPay: Boolean, join: (String) -> Unit, ask: (String) -> Unit) {
    val context = LocalContext.current
    val model = context.model
    val account = r.account
    val busy = r.key in model.running
    val team = v.team
    Heading(t("Team"))
    v.invites.forEach { i ->
        Group {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(t("{owner}’s team {team} invites you.", "owner" to i.owner, "team" to i.name), color = P.fg)
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    PrimaryButton(t("Join"), { join(i.team) }, Modifier.weight(1f), enabled = !busy)
                    SecondaryButton(t("Decline"), { model.peopleDo(r, t("Declined {owner}’s team {team}.", "owner" to i.owner, "team" to i.name), i.team) { it.declineTeam(account, i.team) } }, Modifier.weight(1f), enabled = !busy)
                }
            }
        }
    }
    if (team == null && v.invites.isEmpty()) {
        Text(t("Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items."), color = P.muted)
        SecondaryButton(t("Make a team"), { ask("make") })
    }
    if (team != null && !team.isOwner) {
        val paid = arrayOf("owner" to team.owner, "team" to team.name, "date" to team.until?.let { dayText(it.toLong()) })
        Text(when {
            team.until == null -> t("You’re in {owner}’s team {team}, not paid for yet.", *paid)
            team.paid -> t("You’re in {owner}’s team {team}, paid until {date}.", *paid)
            else -> t("You’re in {owner}’s team {team}, its payment ran out on {date}.", *paid)
        }, color = P.fg)
        // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
        payLink(team.manage, canPay)?.let { url -> Group { NavRow(t("Manage subscription"), t("At {host}", "host" to Uri.parse(url).host)) { browse(context, url) } } }
        TextButton(onClick = { ask("leave") }, enabled = !busy) { Text(t("Leave team"), color = P.danger) }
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
                NavRow(t("Pay for {n} seats", "n" to team.asked.toInt()), t("At {host}", "host" to Uri.parse(url).host)) { browse(context, url) }
            }
            payLink(team.manage, canPay)?.let { url -> NavRow(t("Manage subscription"), t("At {host}", "host" to Uri.parse(url).host)) { browse(context, url) } }
        }
        Text(if (canPay) t("You count as one. On Plaintext Cloud each costs \$0.99 a month or \$3.49 a year.") else t("You count as one."), color = P.muted, style = MaterialTheme.typography.bodySmall)
        if (team.until == null) Text(t("Once it’s paid for, invite the people it pays for."), color = P.muted, style = MaterialTheme.typography.bodySmall)
        if (seatsOffered(team.paid, team.bought, canPay)) SecondaryButton(t("Seats"), { ask("seats") })
    }
}

/** Someone's page: every vault they're in with what they may do there, and what you can do about them. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PersonScreen(at: Route.Person) {
    val model = LocalContext.current.model
    val (r, name) = at
    val account = r.account
    // Which dialog is open ("share", "owner", "disable", "delete"), and the vault, or the team's vaults, to take them out of.
    var ask by rememberSaveable { mutableStateOf("") }
    var removing by remember { mutableStateOf<PersonVault?>(null) }
    var leaving by rememberSaveable { mutableStateOf<List<String>?>(null) }
    val busy = r.key in model.running
    val p = r.page?.people?.firstOrNull { it.username == name }
    PeopleFrame(r, name, rememberScrollState()) { page ->
        if (p == null) { Text(t("They’re not on your People page any more."), color = P.muted); return@PeopleFrame }
        val team = page.teams?.team
        aboutPerson(p, true).ifEmpty { null }?.let { Text(it, color = P.muted) }
        if (!p.isAgent) {
            if (p.verified) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Rounded.Verified, null, tint = P.accent, modifier = Modifier.size(18.dp)); Text(t("Verified"), color = P.fg)
            } else {
                Note(t("Verify them first if you can, so your server can’t swap their key for its own."))
                SecondaryButton(t("Verify"), { model.push(Route.Verify(account, name)) })
            }
            val theirs = p.vaults.filter { it.role != null }
            Heading(t("Vaults they can open"))
            if (theirs.isEmpty()) Text(t("You share no vault with them."), color = P.muted)
            else Group { theirs.forEach { v -> VaultLine(r, name, v) { removing = v } } }
            if (theirs.any { it.manage }) Text(t("Lowering someone’s access replaces the vault key, as removing them does."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            if (!p.disabled && theirs.size < p.vaults.size) PrimaryButton(t("Share a vault"), { ask = "share" }, enabled = !busy, icon = Icons.Rounded.PersonAdd)
            if (team?.isOwner == true && (p.member != null || p.group == PersonGroup.INVITED)) {
                Heading(t("Team"))
                if (p.member != null) {
                    SecondaryButton(t("Hand over the team"), { ask = "owner" }, enabled = !busy)
                    TextButton(onClick = {
                        // The vaults to offer, before the dialog opens.
                        model.act(r.key) { leaving = model.call { it.teamVaults(account, name) } }
                    }, enabled = !busy) { Text(t("Remove from team"), color = P.danger) }
                } else SecondaryButton(t("Cancel invite"), { model.peopleDo(r, t("{name} isn’t invited any more.", "name" to name)) { it.teamUninvite(account, name) } }, enabled = !busy)
            }
        }
        // The server admin's Disable, then Enable or Delete.
        if (page.admin) {
            Heading(t("Account"))
            val named = { label: String -> Modifier.semantics { contentDescription = label } }
            if (p.disabled) {
                SecondaryButton(t("Enable"), { model.peopleDo(r, t("{name} can sign in again.", "name" to name)) { it.enableUser(account, name) } }, named(t("Enable {name}", "name" to name)), enabled = !busy)
                TextButton(onClick = { ask = "delete" }, named(t("Delete {name}", "name" to name)), enabled = !busy) { Text(t("Delete"), color = P.danger) }
            } else TextButton(onClick = { ask = "disable" }, named(t("Disable {name}", "name" to name)), enabled = !busy) { Text(t("Disable"), color = P.danger) }
        }
    }

    val close = { ask = "" }
    val page = r.page
    if (p == null || page == null) return
    val team = page.teams?.team
    removing?.let { v ->
        RemoveFromVaultDialog(name, t("Remove from {vault}", "vault" to vaultName(v.name)), { removing = null }) {
            model.peopleDo(r, t("Removed {name}", "name" to name)) { it.revoke(account, v.id, name) }
        }
    }
    leaving?.let { RemoveFromTeamDialog(account, name, it, onChange = { model.act { model.readPeople(r) } }) { leaving = null } }
    when (ask) {
        "share" -> AddPeople(r, page, p, close)
        "owner" -> if (team != null) TeamForm(t("Hand over the team to {name}?", "name" to name), t("Hand over"), true, close, {
            model.call { it.setTeamOwner(account, name) }
            model.flash(t("{name} owns the team now.", "name" to name))
            model.readPeople(r)
        }) {
            Text(t("They manage it from then on.") + if (team.bought) " " + t("Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.") else "", color = P.muted)
        }
        "disable" -> Confirm(
            t("Disable {name}?", "name" to name),
            if (p.isAgent) t("The agent can’t sign in any more. You can enable it again here, or delete it.")
            else t("They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account.") + "\n\n" +
                t("This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back."),
            t("Disable"), close,
        ) { model.peopleDo(r, t("Disabled {name}.", "name" to name)) { it.disableUser(account, name) } }
        "delete" -> DeleteUserDialog(account, p) { gone -> close(); if (gone) model.pop() }
    }
}

/** A vault someone is in, with what they may do there: a menu and *Remove* when you manage it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun VaultLine(r: Route.People, name: String, v: PersonVault, remove: () -> Unit) {
    val model = LocalContext.current.model
    val role = v.role ?: return
    val title = vaultName(v.name)
    val busy = r.key in model.running
    Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Icon(Icons.Rounded.Lock, null, tint = P.accent)
        Column(Modifier.weight(1f).padding(top = 8.dp, bottom = if (v.manage) 0.dp else 8.dp)) {
            Text(title, color = P.fg, fontWeight = FontWeight.Medium)
            val ends = v.expires?.toLong()?.let { (if (it * 1000 > System.currentTimeMillis()) t("until {date}", "date" to dayText(it)) else t("expired {date}", "date" to dayText(it))) }
            listOfNotNull(if (v.manage) null else roleName(role), ends).joinToString(", ").ifEmpty { null }?.let { Text(it, color = P.muted, style = MaterialTheme.typography.bodySmall) }
            // Under the name, wrapping, as in the vault's own people.
            if (v.manage) FlowRow(Modifier.offset(x = (-12).dp)) {
                RoleMenu(t("Access to {vault}", "vault" to title), role, ROLES, !busy) { to ->
                    // When it ends stays as it was, but an owner's access never does.
                    model.peopleDo(r, nowCan(name, to, v.name)) { it.shareVault(r.account, v.id, name, to, if (to == Role.OWNER) null else v.expires) }
                }
                TextButton(onClick = remove, enabled = !busy) { Text(t("Remove"), Modifier.semantics { contentDescription = t("Remove from {vault}", "vault" to title) }, color = P.danger) }
            }
        }
    }
}

/**
 * *Add people*: by username or with an invite link, the vaults to share with them at once, and a seat in your team, buying
 * one when none is free. With [person] (someone's page), only vaults for them.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AddPeople(r: Route.People, now: PeoplePage, person: PersonRow?, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val model = context.model
    val account = r.account
    // As it opened: a failed try may have bought the seat and used it, and the page read since would offer one more.
    val page = remember { now }
    val offered = remember { person?.vaults?.filter { it.role == null }?.map { it.id to it.name } ?: model.vaults.filter { it.accountId == account && it.shareable }.map { it.id to it.name } }
    val team = if (person == null) page.teams?.team?.takeIf { it.isOwner } else null
    val canPay = remember { linksOut(context) }
    val seat = seatHere(page.seat, canPay)
    val who = remember { Finder(model, account) }
    var byLink by remember { mutableStateOf(false) }
    var give by remember { mutableStateOf(team != null && (seat == Seat.FREE || seat == Seat.BUY)) }
    var picks by remember { mutableStateOf(mapOf<String, Role>()) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var link by remember { mutableStateOf<String?>(null) }
    val buy = give && seat == Seat.BUY
    val name = person?.username ?: who.found?.first
    fun add() {
        busy = true
        error = null
        val (seated, linked) = give to byLink
        val seats = if (buy) page.nextSeats else null
        val vaults = offered.mapNotNull { (id, _) -> picks[id]?.let { VaultPick(id, it) } }
        model.act {
            try {
                if (linked) link = model.call { it.addByLink(account, seated, seats, vaults) }
                else {
                    model.call { it.addPerson(account, name!!, seated, seats, vaults) }
                    model.flash(if (seated) t("Invited {name}.", "name" to name!!) else t("Shared with {name}.", "name" to name!!))
                    onDismiss()
                }
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                error = errorText(e)
            } finally { busy = false }
            // After an error too: some of it may have worked, a seat bought too.
            model.reload()
            model.readPeople(r)
        }
    }
    // The link shows only here: Done closes it.
    val held = { busy || who.finding || link != null }
    ModalBottomSheet(onDismissRequest = { if (!held()) onDismiss() }, containerColor = P.bg, sheetState = heldSheetState(held)) {
        Column(Modifier.navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(if (person != null) t("Share with {name}", "name" to person.username) else t("Add people"), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg)
            link?.let { l ->
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    QrImage(l, 200.dp, t("Invite code"))
                    CodeBlock(l, style = MaterialTheme.typography.bodySmall)
                    Text(t("Send it to them yourself. They scan the code with Plaintext as they create their account, or paste it there."), color = P.muted)
                    PrimaryButton(t("Copy invite"), { model.copy(l, t("Invite")) })
                    SecondaryButton(t("Share invite"), {
                        model.external = true
                        context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, l), null))
                    })
                    TextButton(onClick = onDismiss) { Text(t("Done")) }
                }
                return@Column
            }
            if (person == null && page.link) SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().semantics { contentDescription = t("How to add them") }) {
                SegmentedButton(!byLink, { byLink = false; error = null }, SegmentedButtonDefaults.itemShape(0, 2), enabled = !busy) { Text(t("By username")) }
                SegmentedButton(byLink, { byLink = true; error = null }, SegmentedButtonDefaults.itemShape(1, 2), enabled = !busy) { Text(t("With a link")) }
            }
            if (byLink) Text(t("For someone new to Plaintext: they sign up with it, and the two of you are verified to each other. It works once, for 7 days."), color = P.muted)
            else if (person == null) {
                FindPerson(who, enabled = !busy)
                ErrorNote(who.error)
            }
            if (team != null) {
                if (seat == Seat.UNPAID) Text(t("Once it’s paid for, invite the people it pays for."), color = P.muted)
                else Group {
                    SwitchRow(t("Give them a seat in {team}", "team" to team.name), give, enabled = !busy && seat != Seat.FULL, note = when {
                        give -> t("They join from People in their own Plaintext.")
                        seat != Seat.FULL -> null
                        // Never says where to get more where paying isn't allowed.
                        canPay -> t("No seat is free in {team}. Remove someone, cancel an invite or add seats first.", "team" to team.name)
                        else -> t("No seat is free in {team}. Remove someone or cancel an invite first.", "team" to team.name)
                    }) { give = it }
                }
            }
            if (offered.isNotEmpty()) {
                Heading(t("Vaults to share"))
                Group {
                    offered.forEach { (id, vault) ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Icon(Icons.Rounded.Lock, null, tint = P.accent)
                            Text(vaultName(vault), color = P.fg, modifier = Modifier.weight(1f))
                            RoleMenu(t("Access to {vault}", "vault" to vaultName(vault)), picks[id], listOf(null) + ROLES, !busy) { picks = if (it == null) picks - id else picks + (id to it) }
                        }
                    }
                }
            }
            if (byLink && picks.isNotEmpty()) Text(t("They get the vaults the next time you open Plaintext after they sign up. Until then, whoever has the link can use it, so send it only to them."), color = P.muted)
            if (buy) Text(t("One more seat costs \$0.99 a month or \$3.49 a year on Plaintext Cloud. Your card is charged for it right away."), color = P.fg)
            ErrorNote(error)
            PrimaryButton(
                if (buy) t("Add a seat and invite") else if (byLink) t("Make an invite link") else if (give) t("Invite") else t("Share"), ::add,
                enabled = byLink || (name != null && !who.finding && (give || picks.isNotEmpty())), busy = busy, icon = if (byLink) Icons.Rounded.Link else Icons.Rounded.PersonAdd,
            )
        }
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
private fun RemoveFromTeamDialog(account: String, username: String, vaults: List<String>, onChange: () -> Unit, onDismiss: () -> Unit) {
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
                    onChange()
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
                } finally { model.reload(); onChange() }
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

/** The admin deletes someone's disabled account for good (UI.md "People"), with the admin's own password. */
@Composable
private fun DeleteUserDialog(account: String, user: PersonRow, onDone: (Boolean) -> Unit) {
    val model = LocalContext.current.model
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    fun delete() {
        if (busy || password.isEmpty()) return
        val sk = model.vault.secretKey(account) ?: run { error = t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."); return }
        busy = true
        error = null
        val pw = password
        model.act {
            try {
                model.call { it.deleteUser(account, user.username, sk, pw) }
                model.flash(t("Deleted {name}", "name" to user.username))
                onDone(true)
            } catch (e: Exception) { error = errorText(e) } finally { busy = false }
        }
    }
    HoldLinks(busy)
    AlertDialog(
        // Not while it runs: its error would have nowhere to show.
        onDismissRequest = { if (!busy) onDone(false) },
        title = { Text(t("Delete {name}?", "name" to user.username)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    if (user.isAgent) t("This deletes the agent {name} for good, so its key never works again. Nobody can undo this.", "name" to user.username)
                    else t("This deletes {name}’s account for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults they share stay with the other members. Nobody can undo this or recover the data.", "name" to user.username),
                    color = P.fg,
                )
                Field(t("Password"), password, { password = it }, kind = Input.Password, onDone = { delete() })
                Text(t("Enter your own password, the one for {name}, to confirm.", "name" to (model.account(account)?.username ?: "")), color = P.muted, style = MaterialTheme.typography.bodySmall)
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(modifier = Modifier.unobscured(), enabled = !busy && password.isNotEmpty(), onClick = { delete() }) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(t("Delete"), color = P.danger)
            }
        },
        dismissButton = { TextButton(onClick = { onDone(false) }, enabled = !busy) { Text(t("Cancel")) } },
    )
}
