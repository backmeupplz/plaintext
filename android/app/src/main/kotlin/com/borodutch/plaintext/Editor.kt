package com.borodutch.plaintext

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowDropDown
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.RemoveCircleOutline
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import uniffi.plaintext_ffi.FieldData
import uniffi.plaintext_ffi.ItemData
import uniffi.plaintext_ffi.SectionData
import uniffi.plaintext_ffi.dateHint
import uniffi.plaintext_ffi.dateShown
import uniffi.plaintext_ffi.dateTyped
import uniffi.plaintext_ffi.fillCardType
import uniffi.plaintext_ffi.signInProviders
import uniffi.plaintext_ffi.splitAddress
import uniffi.plaintext_ffi.sshFill
import uniffi.plaintext_ffi.totpCode

/** Each kind of field: its id, the label a new one gets (stored with the item, so English) and the menu's name for it. */
val fieldKinds get() = listOf(
    Triple("text", "Text", t("Text")), Triple("concealed", "Hidden", t("Hidden")), Triple("url", "Website", t("Website")),
    Triple("email", "Email", t("Email")), Triple("phone", "Phone", t("Phone")), Triple("date", "Date", t("Date")),
    Triple("month_year", "Month and year", t("Month and year")), Triple("otp", "One-time code", t("One-time code")),
    Triple("sign_in", "Sign in with", t("Sign in with")),
    Triple("address", "Address", t("Address")), Triple("location", "Location", t("Location")),
    Triple("ssh_key", "SSH key", t("SSH key")),
)

/** A field's name as it shows: a built-in one, stored in English, in the app's language. */
fun fieldName(label: String, none: String = t("Field")) = if (label.isEmpty()) none else t(label)

/** A field being named: [label] is what it starts with, [new] one being added, whose type's name can stay. Or a
 *  [section], which starts empty when it has no name. */
private class Naming(val label: String, val new: Boolean, val section: Boolean = false, val done: (String) -> Unit)

@Composable
fun ItemEditor(r: Route.Edit) {
    val model = LocalContext.current.model
    val original = r.start
    var d by r::draft
    var busy by r::busy
    var error by r::error
    var making by r::making
    var confirmDiscard by remember { mutableStateOf(false) }
    // A new item's id, made up front: a save the server refused still leaves the item on this phone, and saving again
    // must edit it rather than add another.
    val newId = r.newId
    var scanning by remember { mutableStateOf(false) }
    // The name Add section is asking for; null when it isn't asking.
    var sectionName by remember { mutableStateOf<String?>(null) }
    var naming by remember { mutableStateOf<Naming?>(null) }
    // The section to take off, once they say so; null when it isn't asking.
    var removing by remember { mutableStateOf<Int?>(null) }
    // Sections and their fields are told apart by their place, so once a section goes, those after it start over: none
    // shows a hidden value because the one whose place it took did.
    var removed by remember { mutableStateOf(0) }
    fun removeSection(si: Int) { removed++; d = d.copy(sections = d.sections.filterIndexed { i, _ -> i != si }) }
    // A field just added is the one typed into next: the keyboard is still up from its name.
    var added by remember { mutableStateOf(0) }
    val lastField = remember { FocusRequester() }
    LaunchedEffect(added) { if (added > 0) lastField.requestFocus() }
    val loginish = d.kind == "login" || d.kind == "password"
    val vault = model.vault(r.account, r.vault)
    val wide = LocalWide.current
    // Typing on the on-screen keyboard isn't input the activity sees: it keeps the app from locking all the same.
    LaunchedEffect(d) { model.touch() }

    fun close() = model.pop()
    // Not while saving: the save would land with its error nowhere to show.
    fun back() { if (busy) return; if (d != original || r.fresh) confirmDiscard = true else close() }
    fun save() {
        if (d.totp.isNotBlank() && totpCode(d.totp.trim()) == null) { error = t("That isn't a valid one-time code setup."); return }
        if (busy) return
        busy = true
        error = null
        if (model.linkFound) model.dropLink()
        val data = d
        val item = r.item
        val e = model.epoch
        // What the editor is over: the new item opens there only if nothing else opened or closed meanwhile.
        val under = model.stack.getOrNull(model.stack.lastIndex - 1)
        val depth = model.stack.size - 1
        val tab = model.tab
        // Saved on this phone first (no request: milliseconds), so the editor closes at once and the list shows the
        // change; the server gets it in the background (`pushVault`). Over a slow link the old Save waited a pull and a
        // push (DESIGN "Saving an item").
        close()
        model.act {
            try {
                model.call { it.saveHere(r.account, r.vault, item ?: newId, item == null, data) }
            } catch (x: Exception) {
                busy = false
                // Locked meanwhile (before it was kept): nothing shows over the lock screen, the unlock says so.
                if (model.epoch != e) return@act model.saveCutOff(r.account)
                // Another editor opened meanwhile (an Autofill save): that one stays, and the banner says why. Not the one
                // this was over (an Autofill save over a draft): this comes back over it, as typed.
                val top = model.stack.lastOrNull()
                if (top?.isEditor == true && top !== under) return@act model.show(x)
                // Not kept here (a vault this phone knows is read-only, say): the editor again, with what was typed.
                error = errorText(x)
                model.push(r)
                return@act
            }
            busy = false
            // Locked meanwhile: it's kept, and goes out with the unlock's sync. Unlocked again already, that sync may have
            // passed its vault, so it's shown and sent here all the same, without opening it over what's there now.
            val cut = model.epoch != e
            if (cut && (model.locked || model.account(r.account) == null)) return@act
            model.reload()
            // Not over another editor (an Autofill save landed while editing: that one comes back, draft and all), nor
            // over a screen or tab opened meanwhile. On a wide window the new item takes the place of one open beside
            // the list; on a phone Back returns to it.
            if (!cut && item == null && under?.isEditor != true && model.tab == tab && model.stack.size == depth && model.stack.lastOrNull() == under) {
                if (wide && under is Route.Item) model.pop()
                model.push(Route.Item(ItemRef(r.account, r.vault, newId)))
            }
            if (!cut) model.flash(t("Saved"))
            if (!cut && !r.fresh) model.wentWell() // not after Autofill's
            val now = model.epoch
            // Offline it waits for the next sync; the server refusing it (out of storage, a vault now read-only) is said
            // on the banner, and the change stays here as an offline one does.
            try {
                model.call { it.pushVault(r.account, r.vault) }
                if (model.epoch == now) model.reload()
            } catch (x: Exception) {
                if (model.epoch == now) model.show(x)
            }
        }
    }
    // The item's website, for the generator's history.
    val site = d.urls.firstOrNull { it.isNotBlank() } ?: ""
    BackHandler { if (scanning) scanning = false else back() }
    // An item link was opened: its item shows once this closes, so the same question.
    LaunchedEffect(model.linkFound) { if (model.linkFound) { scanning = false; back() } }

    if (scanning) {
        Screen(t("Scan QR code"), onBack = { scanning = false }, close = true) { m ->
            Column(m) {
                Scanner(t("Scan the QR code the website shows when you turn on two-factor authentication.")) { code ->
                    if (totpCode(code) == null) return@Scanner t("That isn't a one-time code setup.")
                    d = d.copy(totp = code)
                    scanning = false
                    null
                }
            }
        }
        return
    }

    Screen(
        if (r.item == null) t("New {kind}", "kind" to kindName(d.kind)) else t("Edit"), onBack = ::back, close = true,
        actions = {
            TextButton(onClick = ::save, enabled = !busy && !making) { if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(t("Save")) }
        },
    ) { m ->
        Column(m.imePadding().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            ErrorNote(error)
            Field(t("Title"), d.title, { d = d.copy(title = it) }, placeholder = kindName(d.kind))
            if (vault != null) Text(t("In {vault}", "vault" to vaultName(vault.name)), color = P.muted, style = MaterialTheme.typography.bodySmall)
            if (loginish) {
                if (d.kind == "login") Field(t("Username"), d.username, { d = d.copy(username = it) }, kind = Input.Username, trailing = { GenerateUsername(site) { d = d.copy(username = it) } })
                PasswordEditor(d.password, site = site) { d = d.copy(password = it) }
                if (d.kind == "login") {
                    d.urls.forEachIndexed { i, u ->
                        Field(t("Website"), u, { v -> d = d.copy(urls = d.urls.toMutableList().also { it[i] = v }) }, kind = Input.Url,
                            trailing = { IconButton(onClick = { d = d.copy(urls = d.urls.filterIndexed { j, _ -> j != i }) }) { Icon(Icons.Rounded.RemoveCircleOutline, t("Remove website"), tint = P.muted) } })
                    }
                    TextButton(onClick = { d = d.copy(urls = d.urls + "") }) { Icon(Icons.Rounded.Add, null); Spacer(Modifier.size(6.dp)); Text(t("Add website")) }
                    SwitchRow(t("Fill only on this subdomain"), d.exactHost, note = t("A login for app.example.com fills there and on anything under it, like www.app.example.com, but not on example.com.")) { d = d.copy(exactHost = it) }
                    Field(
                        t("One-time code"), d.totp, { d = d.copy(totp = it) }, kind = Input.Secret, placeholder = t("Paste an otpauth:// link or the setup key"),
                        trailing = { IconButton(onClick = { scanning = true }) { Icon(Icons.Rounded.QrCodeScanner, t("Scan QR code"), tint = P.accent) } },
                    )
                }
            }
            d.sections.forEachIndexed { si, s -> key(removed) {
                if (s.title.isNotEmpty() || s.fields.isNotEmpty()) SectionHeading(
                    if (s.title.isNotEmpty()) t(s.title) else if (loginish) t("More fields") else t("Details"),
                    onRename = { naming = Naming(s.title, false, section = true) { name -> d = d.copy(sections = d.sections.mapIndexed { i, x -> if (i == si) x.copy(title = name) else x }) } },
                    onRemove = { if (s.fields.any { it.value.isNotEmpty() }) removing = si else removeSection(si) },
                )
                SectionEditor(s, site, model.scope, making, { making = it }, if (si == d.sections.lastIndex) Modifier.focusRequester(lastField).focusGroup() else Modifier, onRename = { fi ->
                    naming = Naming(s.fields[fi].label, false) { name -> d = d.copy(sections = d.sections.mapIndexed { i, x -> if (i == si) x.copy(fields = x.fields.mapIndexed { j, f -> if (j == fi) f.copy(label = name) else f }) else x }) }
                }, onKey = { fi, was, key -> d = sshFill(d, si.toUInt(), fi.toUInt(), was, key) }, onNumber = { ns -> d = d.copy(sections = fillCardType(d.kind, d.sections.toMutableList().also { it[si] = ns })) }, onChange = { ns -> d = d.copy(sections = d.sections.toMutableList().also { it[si] = ns }) })
            } }
            AddField { kind, label ->
                naming = Naming(label, true) { name ->
                    val sections = d.sections.toMutableList()
                    val f = FieldData(name, kind, "", "")
                    if (sections.isEmpty()) sections += SectionData("", listOf(f)) else sections[sections.lastIndex] = sections.last().copy(fields = sections.last().fields + f)
                    d = d.copy(sections = splitAddress(d.kind, sections))
                    // A card's address is several fields, whose last isn't the one to start with.
                    if (kind != "address" || d.kind != "card") added++
                }
            }
            // Add section: a new section with a name, under the others, where Add field then puts new fields.
            TextButton(onClick = { sectionName = "" }) { Icon(Icons.Rounded.Add, null); Spacer(Modifier.size(6.dp)); Text(t("Add section")) }
            Field(t("Notes"), d.notes, { d = d.copy(notes = it) }, singleLine = false)
            SwitchRow(t("Hide notes until revealed"), d.concealNotes) { d = d.copy(concealNotes = it) }
            Field(t("Tags"), d.tags.joinToString(", "), { d = d.copy(tags = it.split(",").map { tag -> tag.trimStart() }) }, note = t("Separate tags with commas."))
            Spacer(Modifier.size(48.dp))
        }
    }
    sectionName?.let { name ->
        SectionNameDialog(name, { sectionName = it }) {
            d = d.copy(sections = d.sections + it)
            sectionName = null
        }
    }
    naming?.let { n -> NamingDialog(n) { naming = null } }
    removing?.let { si ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(t("Remove this section?")) },
            text = { Text(t("This also removes the fields in it.")) },
            confirmButton = { TextButton(onClick = { removing = null; removeSection(si) }) { Text(t("Remove section"), color = P.danger) } },
            dismissButton = { TextButton(onClick = { removing = null }) { Text(t("Cancel")) } },
        )
    }
    if (confirmDiscard) AlertDialog(
        onDismissRequest = { confirmDiscard = false; if (model.linkFound) model.dropLink() },
        title = { Text(t("Discard your changes?")) },
        confirmButton = { TextButton(onClick = { confirmDiscard = false; close() }) { Text(t("Discard changes"), color = P.danger) } },
        dismissButton = { TextButton(onClick = { confirmDiscard = false; if (model.linkFound) model.dropLink() }) { Text(t("Keep editing")) } },
    )
}

/** Asks for the name of a section to add ([onName] with null: don't). */
@Composable
fun SectionNameDialog(name: String, onName: (String?) -> Unit, onAdd: (SectionData) -> Unit) = AlertDialog(
    onDismissRequest = { onName(null) },
    title = { Text(t("Add section")) },
    text = { Field(t("Name"), name, { onName(it) }) },
    confirmButton = {
        TextButton(enabled = name.isNotBlank(), onClick = {
            // With a field to fill, as Add field makes one, so it's never an empty heading.
            val (kind, label) = fieldKinds[0]
            onAdd(SectionData(name.trim(), listOf(FieldData(label, kind, "", ""))))
        }) { Text(t("Add")) }
    },
    dismissButton = { TextButton(onClick = { onName(null) }) { Text(t("Cancel")) } },
)

/** Asks for a field's or a section's name. A built-in one left as it's shown, translated, stays in English. */
@Composable
private fun NamingDialog(n: Naming, onDismiss: () -> Unit) {
    val shown = fieldName(n.label, if (n.section) "" else t("Field"))
    var name by remember { mutableStateOf(shown) }
    fun done() { if (name.isNotBlank()) { onDismiss(); n.done(if (name.trim() == shown.trim()) n.label else name.trim()) } }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (n.section) t("Section name") else t("Field name")) },
        text = { Field(t("Name"), name, { name = it }, suggested = true, onDone = ::done) },
        confirmButton = { TextButton(enabled = name.isNotBlank(), onClick = ::done) { Text(if (n.new) t("Add") else t("Save")) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(t("Cancel")) } },
    )
}

/** A date's or a month's field, shown and typed in the system's own format; [f] keeps the one form every device reads. */
@Composable
private fun DateField(f: FieldData, trailing: @Composable () -> Unit, onChange: (String) -> Unit) {
    val sample = dateSample(LocalContext.current)
    var typed by remember { mutableStateOf<String?>(null) }
    // As typed for as long as that's what the field holds: "5/2027" doesn't turn into "05/2027" under the cursor.
    val text = typed?.takeIf { dateTyped(f.kind, it, sample) == f.value } ?: dateShown(f.kind, f.value, sample)
    Field(fieldName(f.label), text, { typed = it; onChange(dateTyped(f.kind, it, sample)) }, placeholder = dateHint(f.kind, sample), trailing = trailing)
}

/** A hidden field: the eye, then its own options. */
@Composable
private fun SecretField(f: FieldData, options: @Composable () -> Unit, singleLine: Boolean = true, onChange: (String) -> Unit) {
    var shown by remember { mutableStateOf(false) }
    Field(
        fieldName(f.label, t("Hidden")), f.value, onChange, kind = Input.Password, singleLine = singleLine, revealed = shown,
        trailing = {
            Row {
                IconButton(onClick = { shown = !shown }) { Icon(if (shown) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (shown) t("Hide") else t("Show"), tint = P.muted) }
                options()
            }
        },
    )
}

/** The well-known providers a login signs in with; its field takes any other name typed. */
@Composable
private fun Providers(onPick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }) { Icon(Icons.Rounded.ArrowDropDown, t("Choose a provider"), tint = P.muted) }
        DropdownMenu(open, { open = false }) { signInProviders().forEach { DropdownMenuItem({ Text(it) }, { open = false; onPick(it) }) } }
    }
}

/** A section's name, with its own options. */
@Composable
private fun SectionHeading(name: String, onRename: () -> Unit, onRemove: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(name, Modifier.weight(1f), color = P.muted, style = MaterialTheme.typography.labelLarge)
        Box {
            IconButton(onClick = { open = true }) { Icon(Icons.Rounded.MoreVert, "${t("Section options")}: $name", tint = P.muted) }
            DropdownMenu(open, { open = false }) {
                DropdownMenuItem({ Text(t("Rename")) }, { open = false; onRename() })
                DropdownMenuItem({ Text(t("Remove section")) }, { open = false; onRemove() })
            }
        }
    }
}

@Composable
private fun SectionEditor(s: SectionData, site: String, scope: CoroutineScope, making: Boolean, onMaking: (Boolean) -> Unit, last: Modifier, onRename: (Int) -> Unit, onKey: (Int, String, String) -> Unit, onNumber: (SectionData) -> Unit, onChange: (SectionData) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        // Fields are told apart by their place, so once one goes, those after it start over: none shows its value because
        // the one whose place it took did.
        var removed by remember { mutableStateOf(0) }
        s.fields.forEachIndexed { fi, f -> key(removed) {
            // A card's number says what its Type is, unless somebody did.
            fun set(nf: FieldData) = (if (nf.kind == "card_number" && nf.value != f.value) onNumber else onChange)(s.copy(fields = s.fields.toMutableList().also { it[fi] = nf }))
            val options: @Composable () -> Unit = {
                var open by remember { mutableStateOf(false) }
                Box {
                    IconButton(onClick = { open = true }) { Icon(Icons.Rounded.MoreVert, t("Field options"), tint = P.muted) }
                    DropdownMenu(open, { open = false }) {
                        DropdownMenuItem({ Text(t("Rename")) }, { open = false; onRename(fi) })
                        DropdownMenuItem({ Text(t("Remove field")) }, { open = false; removed++; onChange(s.copy(fields = s.fields.filterIndexed { j, _ -> j != fi })) })
                    }
                }
            }
            Box(if (fi == s.fields.lastIndex) last else Modifier) {
                when {
                    f.kind == "concealed" && f.label.contains("password", ignoreCase = true) -> PasswordEditor(f.value, t(f.label), site, options) { set(f.copy(value = it)) }
                    f.kind == "ssh_key" -> Column {
                        SecretField(f, options, singleLine = false) { set(f.copy(value = it)) }
                        SshKeyTools(f.value, scope, making, onMaking) { was, key -> onKey(fi, was, key) }
                    }
                    f.kind == "concealed" || f.kind == "otp" -> SecretField(f, options) { set(f.copy(value = it)) }
                    f.kind == "location" -> Column {
                        Field(fieldName(f.label, t("Location")), f.value, { set(f.copy(value = it)) }, trailing = options, placeholder = t("Address or coordinates"))
                        LocationTools(f.value) { set(f.copy(value = it)) }
                    }
                    f.kind == "sign_in" -> Field(
                        fieldName(f.label, t("Sign in with")), f.value, { set(f.copy(value = it)) },
                        trailing = { Row { Providers { set(f.copy(value = it)) }; options() } },
                    )
                    f.kind == "date" || f.kind == "month_year" -> DateField(f, options) { set(f.copy(value = it)) }
                    else -> Field(
                        fieldName(f.label), f.value, { set(f.copy(value = it)) },
                        kind = when (f.kind) { "url" -> Input.Url; "card_number", "phone" -> Input.Number; else -> Input.Text },
                        singleLine = f.kind != "address", mono = f.kind == "card_number", trailing = options,
                    )
                }
            }
        } }
    }
}

@Composable
fun AddField(onAdd: (String, String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { open = true }) { Icon(Icons.Rounded.Add, null); Spacer(Modifier.size(6.dp)); Text(t("Add field")) }
        DropdownMenu(open, { open = false }) {
            fieldKinds.forEach { (k, label, name) -> DropdownMenuItem({ Text(name) }, { open = false; onAdd(k, label) }) }
        }
    }
}

/** The password field: refresh makes a new one from the last generator settings, the wand opens the generator. [site]: the
 *  item's website, for the generator's history. [options]: a field's own, after those. */
@Composable
fun PasswordEditor(value: String, label: String = t("Password"), site: String = "", options: @Composable () -> Unit = {}, onChange: (String) -> Unit) {
    val context = LocalContext.current
    var shown by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Field(
            label, value, onChange, kind = Input.Password, revealed = shown,
            trailing = {
                Row {
                    IconButton(onClick = { shown = !shown }) { Icon(if (shown) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (shown) t("Hide password") else t("Show password"), tint = P.muted) }
                    IconButton(onClick = { generateFor(context, GenScope.Item).let { context.model.generated(it, username = false, site); onChange(it) }; shown = true }) { Icon(Icons.Rounded.Refresh, t("Replace with a new password"), tint = P.accent) }
                    GenerateOne(GenScope.Item, site) { onChange(it); shown = true }
                    options()
                }
            },
        )
        StrengthMeter(value)
    }
}
