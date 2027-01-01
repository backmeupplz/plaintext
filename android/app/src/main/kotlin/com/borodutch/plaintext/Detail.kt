package com.borodutch.plaintext

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import uniffi.plaintext_ffi.templateFromItem
import uniffi.plaintext_ffi.NoteKind
import uniffi.plaintext_ffi.WifiCode
import uniffi.plaintext_ffi.notesBlocks
import uniffi.plaintext_ffi.wifiCode
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Archive
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.DashboardCustomize
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.StarBorder
import androidx.compose.material.icons.rounded.TextFields
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.plaintext_ffi.FileData
import uniffi.plaintext_ffi.ItemData
import uniffi.plaintext_ffi.ItemSummary
import uniffi.plaintext_ffi.PasskeyData
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.VaultInfo
import uniffi.plaintext_ffi.TotpCode
import uniffi.plaintext_ffi.hiddenKind
import uniffi.plaintext_ffi.historyChange
import uniffi.plaintext_ffi.itemBrand
import uniffi.plaintext_ffi.shownSections
import uniffi.plaintext_ffi.maxAttachment
import uniffi.plaintext_ffi.siteIconHost
import uniffi.plaintext_ffi.totpCode
import java.io.File
import java.util.UUID

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ItemDetail(ref: ItemRef) {
    val context = LocalContext.current
    val model = context.model
    val data = remember(ref, model.version) { runCatching { model.core.item(ref.account, ref.vault, ref.item) }.getOrNull() }
    if (data == null) {
        Screen(t("Item"), onBack = { model.pop() }) { m -> Box(m) { EmptyState(Icons.Rounded.Archive, t("This item is no longer here.")) } }
        return
    }
    val vault = model.vault(ref.account, ref.vault)
    val canWrite = vault?.role != null && vault.role != Role.READER
    // In Recently Deleted: it can be restored or deleted for good, not changed.
    val trashed = data.trashed > 0uL
    val canEdit = canWrite && !trashed
    var more by remember { mutableStateOf(false) }
    var sharing by remember { mutableStateOf(false) }
    var moving by remember { mutableStateOf(false) }
    var large by remember { mutableStateOf<String?>(null) }
    val watch = model.watch.firstOrNull { it.accountId == ref.account && it.vaultId == ref.vault && it.id == ref.item }
    // Each flag change sends both flags as they are now: one waits for the other, or it would undo it.
    val flagging = "flags/${ref.key}" in model.running
    // An earlier version open in the item's place, by when it was saved (a sync meanwhile may move its index). Here,
    // not on the stack, so going back finds the item where it was scrolled to.
    var opened by remember(ref) { mutableStateOf<ULong?>(null) }
    val scroll = rememberScrollState()
    opened?.let { at ->
        // Only this version: a Restore finishing after another one was opened leaves that one open.
        VersionPage(ref, at, canEdit) { if (opened == at) opened = null }
        return
    }

    Screen(
        data.title.ifEmpty { t("Untitled") }, onBack = { model.pop() },
        actions = {
            if (trashed) {
                if (canWrite) {
                    TextButton(onClick = { model.restore(ref) }) { Text(t("Restore")) }
                    TextButton(onClick = { model.summary(ref)?.let { model.purging = it } }) { Text(t("Delete for good"), color = P.danger) }
                }
            } else {
                IconButton(onClick = { model.setFlags(ref, !data.favorite, data.archived) }, enabled = !flagging) {
                    Icon(if (data.favorite) Icons.Rounded.Star else Icons.Rounded.StarBorder, if (data.favorite) t("Remove from Favorites") else t("Add to Favorites"))
                }
                if (canEdit) IconButton(onClick = { model.edit(ref) }) { Icon(Icons.Rounded.Edit, t("Edit")) }
                Box {
                    IconButton(onClick = { more = true }) { Icon(Icons.Rounded.MoreVert, t("More actions")) }
                    DropdownMenu(more, { more = false }) {
                        DropdownMenuItem({ Text(t("Share…")) }, { more = false; sharing = true }, leadingIcon = { Icon(Icons.Rounded.Share, null) })
                        DropdownMenuItem({ Text(t("Copy item link")) }, { more = false; model.copyLink(ref) }, leadingIcon = { Icon(Icons.Rounded.Link, null) })
                        // Its fields, never what's in them: in its own vault when it can be, else where new items go.
                        DropdownMenuItem({ Text(t("Save as template")) }, { more = false; model.newTemplate(templateFromItem(data), if (canEdit) ref.account to ref.vault else null) }, leadingIcon = { Icon(Icons.Rounded.DashboardCustomize, null) })
                        if (canEdit) DropdownMenuItem({ Text(t("Move to vault…")) }, { more = false; moving = true })
                        if (canEdit) DropdownMenuItem({ Text(if (data.archived) t("Unarchive") else t("Archive")) }, { more = false; model.setFlags(ref, data.favorite, !data.archived) }, leadingIcon = { Icon(Icons.Rounded.Archive, null) }, enabled = !flagging)
                        if (canEdit) DropdownMenuItem({ Text(t("Delete"), color = P.danger) }, { more = false; model.delete(ref, data.title) }, leadingIcon = { Icon(Icons.Rounded.Delete, null, tint = P.danger) })
                    }
                }
            }
        },
    ) { m ->
        Column(m.verticalScroll(scroll).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp), modifier = Modifier.padding(vertical = 8.dp)) {
                // A stranger's vault's item is never asked for its icon: it could name a host of theirs (DESIGN "A stranger's vault").
                ItemTile(data.title, itemBrand(data.title, data.urls, data.kind, data.sections), ref.account, if (vault?.trusted == true) siteIconHost(data.urls) else "", 56, first = true)
                Column {
                    Text(data.title.ifEmpty { t("Untitled") }, style = MaterialTheme.typography.titleLarge.copy(textDirection = TextDirection.Content), fontWeight = FontWeight.SemiBold, color = P.fg)
                    Text(listOfNotNull(vault?.name?.let(::vaultName), kindName(data.kind)).joinToString(" · "), color = P.muted)
                }
            }
            if (trashed) Text(t("Deleted {date}. It’s deleted for good 30 days after that.", "date" to dateText(data.trashed.toLong())), color = P.muted)
            if (watch != null || model.breached[ref.key] != null) WatchNotes(ref, watch, model.breached[ref.key], if (canEdit) ({ model.dismiss(it, ref, data.title, true) }) else null)

            ItemFields(data) { large = it }
            Related(ref, canEdit)
            Attachments(ref, data, canEdit)
            Passkeys(ref, canEdit)
            if (data.passwordHistory.isNotEmpty()) {
                Text(t("Password history"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
                Group { data.passwordHistory.forEach { FieldRow(dateText(it.changed.toLong()), it.password, secret = true, onLarge = null) } }
            }
            if (data.history.isNotEmpty()) History(ref) { opened = it }
            Text(t("Created {created} · Updated {updated}", "created" to dateText(data.created.toLong()), "updated" to dateText(data.updated.toLong())), color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(vertical = 16.dp))
        }
    }
    large?.let { LargeType(it) { large = null } }
    if (sharing) ShareItemSheet(ref, data.title) { sharing = false }
    if (moving) MoveSheet(ref) { moving = false }
}

/** An item's fields, notes and tags as the item's page shows them, an earlier version's too. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ItemFields(data: ItemData, onLarge: (String) -> Unit) {
    val sample = dateSample(LocalContext.current)
    if (data.username.isNotEmpty() || data.password.isNotEmpty() || data.totp.isNotEmpty() || data.urls.isNotEmpty()) Group {
        if (data.username.isNotEmpty()) FieldRow(t("Username"), data.username, secret = false, onLarge = null)
        if (data.password.isNotEmpty()) FieldRow(t("Password"), data.password, secret = true, onLarge = { onLarge(data.password) })
        if (data.totp.isNotEmpty()) TotpRow(data.totp)
        data.urls.forEach { u -> UrlRow(u) }
    }
    remember(data) { shownSections(data.kind, data.sections) }.forEach { s ->
        val fields = s.fields.filter { it.value.isNotEmpty() }
        if (fields.isEmpty()) return@forEach
        // Built-in section titles are translated; a custom one stays as typed.
        if (s.title.isNotEmpty()) Text(t(s.title), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
        Group {
            fields.forEach { f ->
                when {
                    f.kind == "otp" -> TotpRow(f.value, t(f.label))
                    f.kind == "url" -> UrlRow(f.value, t(f.label))
                    f.kind == "location" -> LocationRow(fieldName(f.label, t("Location")), f.value)
                    else -> FieldRow(fieldName(f.label), uniffi.plaintext_ffi.dateShown(f.kind, f.value, sample), secret = hiddenKind(f.kind), onLarge = if (hiddenKind(f.kind)) ({ onLarge(f.value) }) else null)
                }
            }
        }
    }
    WifiCodeCard(data)
    SshKeyRows(data)
    if (data.notes.isNotEmpty()) Group { NotesRow(data.notes, data.concealNotes) }
    if (data.tags.isNotEmpty()) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            data.tags.forEach { Text("#$it", color = P.muted, modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(P.surface).padding(horizontal = 8.dp, vertical = 4.dp)) }
        }
    }
}

/** The notes with a button that copies them as typed; [secret] ones are dots until revealed, and never selectable: a
 *  selection skips the clipboard's auto-clear. */
@Composable
private fun NotesRow(notes: String, secret: Boolean) {
    val model = LocalContext.current.model
    var shown by remember(notes, secret) { mutableStateOf(!secret) }
    val label = t("Notes")
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 12.dp)) {
        Column(Modifier.weight(1f).padding(top = 6.dp)) {
            Text(label, color = P.muted, style = MaterialTheme.typography.labelMedium)
            if (!shown) Text("••••••••••••", color = P.fg, style = MaterialTheme.typography.bodyLarge)
            else if (secret) NotesText(notes)
            else SelectionContainer { NotesText(notes) }
        }
        if (secret) IconButton(onClick = { shown = !shown }) { Icon(if (shown) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (shown) t("Hide {label}", "label" to lower(label)) else t("Reveal {label}", "label" to lower(label)), tint = P.muted) }
        IconButton(onClick = { model.copyValue(notes, label, sensitive = secret) }) { Icon(Icons.Rounded.ContentCopy, t("Copy {label}", "label" to lower(label)), tint = P.accent) }
    }
}

/** Notes with their Markdown shown, as the core reads it (`notesBlocks`, DESIGN "Notes"): only styled text, since anyone
 *  who can write to the vault wrote them. A link's address is always in the text. */
@Composable
private fun NotesText(notes: String) {
    val context = LocalContext.current
    val blocks = remember(notes) { notesBlocks(notes) }
    val body = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content)
    Column {
        blocks.forEachIndexed { i, b ->
            val text = buildAnnotatedString {
                b.spans.forEach { s ->
                    val style = SpanStyle(
                        fontWeight = if (s.bold) FontWeight.Bold else null, fontStyle = if (s.italic) FontStyle.Italic else null,
                        fontFamily = if (s.code) Mono else null, background = if (s.code) P.code else Color.Unspecified,
                    )
                    val run: AnnotatedString.Builder.() -> Unit = { withStyle(style) { append(s.text) } }
                    s.link?.let { u -> withLink(LinkAnnotation.Clickable(u, TextLinkStyles(SpanStyle(color = P.accent, textDecoration = TextDecoration.Underline))) { openNoteLink(context, u) }, run) } ?: run()
                }
            }
            val top = Modifier.padding(top = if (i == 0) 2.dp else if (b.kind == NoteKind.HEADING) 14.dp else if (b.kind == NoteKind.ITEM && blocks[i - 1].kind == NoteKind.ITEM) 2.dp else 8.dp)
            when (b.kind) {
                NoteKind.TEXT -> Text(text, top, color = P.fg, style = body)
                NoteKind.HEADING -> Text(
                    text, top.semantics { heading() }, color = P.fg, fontWeight = FontWeight.SemiBold,
                    style = (if (b.level.toInt() == 1) MaterialTheme.typography.titleLarge else MaterialTheme.typography.titleMedium).copy(textDirection = TextDirection.Content),
                )
                NoteKind.ITEM -> Row(top.padding(start = 18.dp * b.level.toInt()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(b.marker, color = P.muted, style = body)
                    Text(text, color = P.fg, style = body)
                }
                NoteKind.CODE -> Text(text, top.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(P.code).padding(10.dp), color = P.fg, fontFamily = Mono, style = MaterialTheme.typography.bodyMedium.copy(textDirection = TextDirection.Ltr))
            }
        }
    }
}

/** A link in a note, `https`, `http` or `mailto` only (the core gives no other). */
private fun openNoteLink(context: Context, url: String) {
    val action = if (url.startsWith("mailto:")) Intent.ACTION_SENDTO else Intent.ACTION_VIEW
    runCatching { context.startActivity(Intent(action, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

/** A Wi-Fi item's code for a phone's camera (DESIGN "Wi-Fi codes"): it holds the password, so it's drawn only on a tap,
 *  as a password shows, and goes with the item's page. Nothing for any other item. */
@Composable
private fun WifiCodeCard(data: ItemData) {
    val code = remember(data) { wifiCode(data) } ?: return
    var shown by remember(data) { mutableStateOf(false) }
    Group {
        when (code) {
            is WifiCode.Enterprise -> Text(t("Networks that sign each person in (WPA Enterprise) can't be joined with a QR code."), color = P.muted, modifier = Modifier.padding(12.dp))
            is WifiCode.Code -> {
                TextButton(onClick = { shown = !shown }, modifier = Modifier.padding(horizontal = 4.dp)) {
                    Icon(Icons.Rounded.QrCode2, null, tint = P.accent)
                    Text(if (shown) t("Hide QR code") else t("Show QR code"), color = P.accent, modifier = Modifier.padding(start = 8.dp))
                }
                if (shown) Column(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    QrImage(code.text, 240.dp, t("Wi-Fi QR code"))
                    Text(t("Scan it with a phone's camera to join the network. Anyone who can see it can join too."), color = P.muted)
                }
            }
        }
    }
}

/** The items that belong with this one (UI.md "Item detail"), each opening on a tap, and where the item can be changed,
 *  taken off, and more added. */
@Composable
private fun Related(ref: ItemRef, canEdit: Boolean) {
    val model = LocalContext.current.model
    val items = remember(ref, model.version) { model.core.relatedItems(ref.account, ref.vault, ref.item) }
    var picking by remember(ref) { mutableStateOf(false) }
    if (items.isEmpty() && !canEdit) return
    Text(t("Related items"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
    Group {
        items.forEach { s ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                ItemLine(s, Modifier.weight(1f)) { model.push(Route.Item(s.ref)) }
                if (canEdit) IconButton(onClick = { model.setRelated(ref, s.id, false) }, enabled = "related/${ref.key}/${s.id}" !in model.running) {
                    Icon(Icons.Rounded.Close, t("Remove {name} from related items", "name" to s.title.ifEmpty { t("Untitled") }), tint = P.muted)
                }
            }
        }
        if (canEdit) Row(Modifier.fillMaxWidth().clickable { picking = true }.heightIn(min = 52.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Icon(Icons.Rounded.Add, null, tint = P.accent)
            Text(t("Add related item"), color = P.accent)
        }
    }
    if (picking) RelatedPicker(ref, items) { picking = false }
}

@Composable
private fun ItemLine(s: ItemSummary, modifier: Modifier = Modifier, second: String = s.subtitle, onClick: () -> Unit) {
    Row(modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 56.dp).padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        ItemTile(s.title, s.brand, s.accountId, s.iconHost, 32)
        Column {
            Text(s.title.ifEmpty { t("Untitled") }, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content), maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(second.ifEmpty { kindName(s.kind) }, color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr), maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** Pick another item of the same vault to show on this one's page. */
@Composable
private fun RelatedPicker(ref: ItemRef, related: List<ItemSummary>, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    var query by remember { mutableStateOf("") }
    val items = remember(query, model.version) { model.core.items(ref.account, ref.vault, query, false).filter { s -> s.id != ref.item && related.none { it.id == s.id } } }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(t("Add related item")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(t("Pick an item in the same vault. Each will show the other on its page."), color = P.muted)
                Field(t("Search"), query, { query = it })
                if (items.isEmpty()) Text(if (query.isEmpty()) t("This vault has no other items to add.") else t("No matches"), color = P.muted)
                LazyColumn(Modifier.heightIn(max = 320.dp), rememberListState(items)) {
                    items(items, key = { it.id }) { s -> ItemLine(s) { onDismiss(); model.setRelated(ref, s.id, true) } }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(t("Cancel")) } },
    )
}

/** Rows grouped on a surface card, as in a settings list. */
@Composable
fun Group(content: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(P.surface).padding(vertical = 4.dp)) { content() }
}

/** Label above value. Tapping copies; secrets show dots with reveal and large-type buttons, never selectable text.
 *  [what]: what the value is, when the label doesn't say. [fromItem]: an item's value (*Minimize after copying*). */
@Composable
fun FieldRow(label: String, value: String, secret: Boolean, mono: Boolean = secret, what: String = label, fromItem: Boolean = true, onLarge: (() -> Unit)?) {
    val model = LocalContext.current.model
    val copy = { leave: Boolean -> if (fromItem) model.copyValue(value, what, sensitive = secret, leave = leave) else model.copy(value, what, sensitive = secret) }
    var shown by remember(value) { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth().clickable { copy(false) }.heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(label, color = P.muted, style = MaterialTheme.typography.labelMedium)
            Text(
                if (secret && !shown) "••••••••••••" else value, color = P.fg,
                fontFamily = if (mono) Mono else null, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.ContentOrLtr),
            )
        }
        if (secret) IconButton(onClick = { shown = !shown }) { Icon(if (shown) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (shown) t("Hide {label}", "label" to lower(what)) else t("Reveal {label}", "label" to lower(what)), tint = P.muted) }
        if (onLarge != null) IconButton(onClick = onLarge) { Icon(Icons.Rounded.TextFields, t("Show {label} in large type", "label" to lower(label)), tint = P.muted) }
        IconButton(onClick = { copy(true) }) { Icon(Icons.Rounded.ContentCopy, t("Copy {label}", "label" to lower(what)), tint = P.accent) }
    }
}

@Composable
private fun UrlRow(url: String, label: String = t("Website")) {
    val context = LocalContext.current
    Row(
        Modifier.fillMaxWidth().clickable { openUrl(context, url) }.heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(label, color = P.muted, style = MaterialTheme.typography.labelMedium)
            Text(url, color = P.accent, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr))
        }
        IconButton(onClick = { context.model.copyValue(url, label, sensitive = false) }) { Icon(Icons.Rounded.ContentCopy, t("Copy {label}", "label" to lower(label)), tint = P.muted) }
        Icon(Icons.AutoMirrored.Rounded.OpenInNew, null, tint = P.muted, modifier = Modifier.padding(end = 12.dp))
    }
}

fun openUrl(context: Context, url: String) {
    val u = if (url.contains("://")) url else "https://$url"
    if (!u.startsWith("https://") && !u.startsWith("http://")) return
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(u)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

/** The current code with a countdown ring; tap copies; the next code shows in the last five seconds. */
@Composable
fun TotpRow(spec: String, label: String = t("One-time code")) {
    val model = LocalContext.current.model
    var code by remember(spec) { mutableStateOf<TotpCode?>(totpCode(spec)) }
    LaunchedEffect(spec) { while (true) { code = totpCode(spec); delay(1_000) } }
    val c = code
    if (c == null) { FieldRow(label, t("That one-time code setup isn't valid."), secret = false, onLarge = null); return }
    val grouped = { s: String -> if (s.length == 6) s.take(3) + " " + s.drop(3) else s }
    Row(
        Modifier.fillMaxWidth().clickable { model.copyValue(c.code, t("One-time code"), leave = false) }.heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(label, color = P.muted, style = MaterialTheme.typography.labelMedium)
            Text(grouped(c.code), color = P.fg, fontFamily = Mono, style = MaterialTheme.typography.titleLarge.copy(textDirection = TextDirection.ContentOrLtr))
            if (c.remaining <= 5u) Text(t("Next: {code}", "code" to grouped(c.next)), color = P.muted, fontFamily = Mono, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr))
        }
        Box(contentAlignment = Alignment.Center, modifier = Modifier.semantics { contentDescription = t("{n} seconds left", "n" to c.remaining.toLong()) }) {
            CircularProgressIndicator(progress = { c.remaining.toFloat() / c.period.toFloat() }, modifier = Modifier.size(32.dp), strokeWidth = 3.dp, color = if (c.remaining <= 5u) P.warn else P.accent, trackColor = P.line)
            Text("${c.remaining}", style = MaterialTheme.typography.labelSmall, color = P.muted)
        }
        IconButton(onClick = { model.copyValue(c.code, t("One-time code")) }) { Icon(Icons.Rounded.ContentCopy, t("Copy one-time code"), tint = P.accent) }
    }
}

/** [onDismiss]: *Dismiss* on the notes that can be, where the item can be edited (UI.md "Watchtower" → Dismissing). */
@Composable
private fun WatchNotes(ref: ItemRef, w: uniffi.plaintext_ffi.WatchItem?, breached: ULong?, onDismiss: ((uniffi.plaintext_ffi.Finding) -> Unit)?) {
    @Composable
    fun line(f: uniffi.plaintext_ffi.Finding, text: String) = Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) { Note(text) }
        if (onDismiss != null) TextButton(onClick = { onDismiss(f) }) { Text(t("Dismiss")) }
    }
    val model = LocalContext.current.model
    val wide = LocalWide.current
    /** The others of [group] under the note about them, five at most, then the way to all of them. */
    @Composable
    fun others(f: uniffi.plaintext_ffi.Finding, group: List<ItemSummary>?) {
        group?.filter { it.ref != ref }?.take(5)?.forEach { s -> ItemLine(s, second = model.secondary(s)) { model.push(Route.Item(s.ref)) } }
        TextButton(onClick = { model.showInWatchtower(f, beside = wide) }) { Text(t("Show in Watchtower")) }
    }
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(P.surface).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (breached != null) Note(t("This password appeared in {n} data breaches. Change it.", "n" to breached.toLong()))
        w?.findings?.forEach { f ->
            when (f) {
                uniffi.plaintext_ffi.Finding.BREACHED_SITE -> line(f, t("{site} had a data breach on {date}, after this password was set. Change it.", "site" to w.breach, "date" to dayText(w.breachDay.toLong())))
                uniffi.plaintext_ffi.Finding.WEAK -> Note(t("This password is easy to guess. Change it."))
                uniffi.plaintext_ffi.Finding.REUSED -> {
                    Note(t("This password is reused in {n} other items. Change it.", "n" to w.reusedWith.toLong()))
                    others(f, model.reused.map { it.items }.firstOrNull { g -> g.any { it.ref == ref } })
                }
                uniffi.plaintext_ffi.Finding.UNSECURED -> Note(t("This website address doesn't use https."))
                uniffi.plaintext_ffi.Finding.EXPIRING -> {
                    val day = "date" to dayText(w.expires.toLong())
                    line(f, if (w.expired) t("This expired on {date}. Update it, or archive it if you don’t need it any more.", day) else t("This expires on {date}.", day))
                }
                uniffi.plaintext_ffi.Finding.DUPLICATE -> {
                    Note(t("This looks like a copy of {n} other items in this vault. Watchtower can merge them.", "n" to w.copies.toLong()))
                    others(f, model.duplicates.map { it.items }.firstOrNull { g -> g.any { it.ref == ref } })
                }
                uniffi.plaintext_ffi.Finding.NO_TWO_FACTOR -> line(f, t("This site offers two-factor authentication. Add a one-time code."))
                uniffi.plaintext_ffi.Finding.PASSKEY_AVAILABLE -> line(f, t("This site takes passkeys. You can make one in your account’s settings there."))
            }
        }
    }
}

/** The History section (UI.md "Item detail" → History): one row per save, newest first, saying what it changed; the
 *  item as it is now on top, each earlier version opening read-only through [onOpen] (by when it was saved). */
@Composable
private fun History(ref: ItemRef, onOpen: (ULong) -> Unit) {
    val model = LocalContext.current.model
    val entries = remember(ref, model.version) { runCatching { model.core.itemHistory(ref.account, ref.vault, ref.item) }.getOrNull() } ?: return
    Text(t("History"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
    Group {
        entries.forEach { e ->
            val earlier = e.version != null
            Row(
                Modifier.fillMaxWidth().clickable(enabled = earlier, onClickLabel = t("Open this version")) { onOpen(e.updated) }.heightIn(min = 56.dp).padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    // Titles, labels, tags and file names come from whoever saved the item: their own direction.
                    Text(e.changes.joinToString(", ", transform = ::changeText), color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content))
                    Text(if (earlier) dateText(e.updated.toLong()) else t("Now · {date}", "date" to dateText(e.updated.toLong())), color = P.muted, style = MaterialTheme.typography.bodySmall)
                }
                if (earlier) Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, null, tint = P.muted)
            }
        }
    }
    Text(t("Plaintext keeps the last 10 versions."), color = P.muted, style = MaterialTheme.typography.bodySmall)
}

/** One line of an item's History in the app's language (ffi `historyChange`, so every app words it the same);
 *  `{what}` is a field's label, a built-in one translated. A line it doesn't know (a newer core's) shows as written. */
fun changeText(line: String): String {
    val c = historyChange(line) ?: return line
    val name = c.name ?: return t(c.template)
    return when (name) {
        "n" -> t(c.template, "n" to (c.value?.toLongOrNull() ?: 0L))
        "what" -> t(c.template, "what" to t(c.value.orEmpty()))
        else -> t(c.template, name to c.value)
    }
}

/** An earlier version, saved [at], read-only in the item's place and laid out like it, with *Restore…*, which asks first. */
@Composable
private fun VersionPage(ref: ItemRef, at: ULong, canRestore: Boolean, onBack: () -> Unit) {
    val model = LocalContext.current.model
    BackHandler(onBack = onBack)
    // Found by when it was saved each time: a sync meanwhile may have moved it.
    val v = remember(ref, at, model.version) {
        runCatching {
            val i = model.core.item(ref.account, ref.vault, ref.item).history.indexOfFirst { it.updated == at }
            if (i < 0) null else model.core.itemVersion(ref.account, ref.vault, ref.item, i.toUInt())
        }.getOrNull()
    }
    var asking by remember { mutableStateOf(false) }
    var large by remember { mutableStateOf<String?>(null) }
    val date = dateText(at.toLong())
    Screen(
        v?.title?.ifEmpty { t("Untitled") } ?: t("History"), onBack = onBack,
        actions = { if (canRestore && v != null) TextButton(onClick = { asking = true }, enabled = "version/${ref.key}" !in model.running) { Text(t("Restore…")) } },
    ) { m ->
        if (v == null) { Box(m) { EmptyState(Icons.Rounded.History, t("This version can't be read.")) }; return@Screen }
        Column(m.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp), modifier = Modifier.padding(vertical = 8.dp)) {
                // As on the item: a stranger's vault's item is never asked for its icon.
                val trusted = model.vault(ref.account, ref.vault)?.trusted == true
                ItemTile(v.title, itemBrand(v.title, v.urls, v.kind, v.sections), ref.account, if (trusted) siteIconHost(v.urls) else "", 56, first = true)
                Column {
                    Text(v.title.ifEmpty { t("Untitled") }, style = MaterialTheme.typography.titleLarge.copy(textDirection = TextDirection.Content), fontWeight = FontWeight.SemiBold, color = P.fg)
                    Text(t("Version from {date}", "date" to date), color = P.muted)
                }
            }
            ItemFields(v) { large = it }
            Spacer(Modifier.height(16.dp))
        }
    }
    large?.let { LargeType(it) { large = null } }
    if (asking) AlertDialog(
        onDismissRequest = { asking = false },
        title = { Text(t("Restore the version from {date}", "date" to date)) },
        text = { Text(t("The item goes back to how it was then. What it is now stays in its history.")) },
        confirmButton = {
            TextButton(onClick = {
                asking = false
                model.act("version/${ref.key}") {
                    val e = model.epoch
                    // Found by when it was saved under the lock that restores it: a sync meanwhile may have moved it.
                    model.call { c ->
                        try {
                            c.restoreVersionAt(ref.account, ref.vault, ref.item, at)
                        } catch (_: uniffi.plaintext_ffi.PlaintextException.NotFound) {
                            throw UserError(t("This version can't be read.")) // dropped by the cap meanwhile
                        }
                    }
                    // Locked meanwhile (offline, the call can wait out a timeout): nothing to show.
                    if (model.epoch != e) return@act
                    model.reload()
                    onBack()
                    model.flash(t("Version restored"))
                }
            }) { Text(t("Restore")) }
        },
        dismissButton = { TextButton(onClick = { asking = false }) { Text(t("Cancel")) } },
    )
}

/** The item's passkeys (site, user name, when made), each with Delete, which asks first, where the item can be edited. */
@Composable
private fun Passkeys(ref: ItemRef, canEdit: Boolean) {
    val model = LocalContext.current.model
    val p = remember(ref, model.version) { runCatching { model.core.itemPasskeys(ref.account, ref.vault, ref.item) }.getOrNull() } ?: return
    var removing by remember { mutableStateOf<PasskeyData?>(null) }
    if (p.passkeys.isEmpty() && p.unreadable == 0u) return
    Text(t("Passkeys"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
    if (p.passkeys.isNotEmpty()) Group {
        p.passkeys.forEach { k ->
            Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(Icons.Rounded.Key, null, tint = P.muted)
                Column(Modifier.weight(1f)) {
                    Text(k.rpId, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.ContentOrLtr))
                    val sub = listOf(k.userName, if (k.created > 0uL) t("Created {date}", "date" to dateText(k.created.toLong())) else "").filter { it.isNotEmpty() }
                    if (sub.isNotEmpty()) Text(sub.joinToString(" · "), color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.Content))
                }
                if (canEdit) IconButton(onClick = { removing = k }, enabled = "passkey/${ref.key}" !in model.running) {
                    Icon(Icons.Rounded.Delete, t("Delete the passkey for {site}", "site" to k.rpId), tint = P.danger)
                }
            }
        }
    }
    if (p.unreadable > 0u) Text(t("{n} passkeys couldn't be imported.", "n" to p.unreadable.toLong()), color = P.muted, style = MaterialTheme.typography.bodySmall)
    removing?.let { k ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(t("Delete the passkey for {site}?", "site" to k.rpId)) },
            text = { Text(t("You won't be able to sign in to that site with it on any of your devices. This can't be undone.")) },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    model.act("passkey/${ref.key}") {
                        val e = model.epoch
                        model.call { it.removePasskey(ref.account, ref.vault, ref.item, k.credentialId) }
                        if (model.epoch != e) return@act
                        model.reload()
                        model.flash(t("Passkey deleted"))
                    }
                }) { Text(t("Delete"), color = P.danger) }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text(t("Cancel")) } },
        )
    }
}

/** One character per box; digits and symbols tinted differently. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LargeType(text: String, onDismiss: () -> Unit) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(Modifier.padding(16.dp).clip(RoundedCornerShape(14.dp)).background(P.bg).clickable(onClick = onDismiss).padding(16.dp)) {
            // Left to right in a right-to-left language too, so the characters keep their order.
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) { FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                text.forEachIndexed { i, ch ->
                    val color = when {
                        ch.isDigit() -> P.accent
                        !ch.isLetter() -> P.warn
                        else -> P.fg
                    }
                    Column(
                        Modifier.clip(RoundedCornerShape(6.dp)).background(if (i % 2 == 0) P.surface else P.code).padding(horizontal = 6.dp, vertical = 4.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(ch.toString(), fontFamily = Mono, fontSize = 30.sp, color = color, fontWeight = FontWeight.SemiBold)
                        Text("${i + 1}", fontSize = 10.sp, color = P.muted)
                    }
                }
            } }
            TextButton(onClick = onDismiss, modifier = Modifier.align(Alignment.End)) { Text(t("Done")) }
        }
    }
}

@Composable
private fun Attachments(ref: ItemRef, data: ItemData, canEdit: Boolean) {
    val context = LocalContext.current
    val model = context.model
    var busy by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf<FileData?>(null) }
    var removing by remember { mutableStateOf<FileData?>(null) }
    val add = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        busy = true
        model.act {
            try {
                val (name, bytes) = withContext(Dispatchers.IO) { readUri(context, uri) }
                model.call { it.attachFile(ref.account, ref.vault, ref.item, name, bytes) }
                model.reload()
                model.flash(t("Attached {name}", "name" to name))
            } finally { busy = false }
        }
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        val f = saving ?: return@rememberLauncherForActivityResult
        saving = null
        if (uri == null) return@rememberLauncherForActivityResult
        model.act("file/${f.id}") {
            val bytes = model.call { it.downloadFile(ref.account, ref.vault, ref.item, f.id) }
            withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri, "wt")?.use { it.write(bytes) } } ?: throw UserError(t("Couldn't save the file there. Try another place."))
            model.flash(t("Saved {name}", "name" to f.name))
        }
    }
    if (data.files.isEmpty() && !canEdit) return
    Text(t("Attachments"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
    Group {
        data.files.forEach { f ->
            var menu by remember { mutableStateOf(false) }
            Box {
                // Not while it downloads or goes: another action on it would be dropped.
                Row(Modifier.fillMaxWidth().clickable(enabled = "file/${f.id}" !in model.running) { menu = true }.heightIn(min = 52.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if ("file/${f.id}" in model.running) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                    else Icon(Icons.Rounded.AttachFile, null, tint = P.muted)
                    Column(Modifier.weight(1f)) {
                        Text(f.name, color = P.fg)
                        Text(android.text.format.Formatter.formatShortFileSize(context, f.size.toLong()), color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                }
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem({ Text(t("Open")) }, { menu = false; model.act("file/${f.id}") { shareFile(context, ref, f, Intent.ACTION_VIEW) } })
                    DropdownMenuItem({ Text(t("Share…")) }, { menu = false; model.act("file/${f.id}") { shareFile(context, ref, f, Intent.ACTION_SEND) } })
                    DropdownMenuItem({ Text(t("Save to Files…")) }, { menu = false; saving = f; model.external = true; save.launch(f.name) })
                    if (canEdit) DropdownMenuItem({ Text(t("Remove"), color = P.danger) }, { menu = false; removing = f })
                }
            }
        }
        if (canEdit) {
            Row(Modifier.fillMaxWidth().clickable(enabled = !busy) { model.external = true; add.launch(arrayOf("*/*")) }.heightIn(min = 52.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Icon(Icons.Rounded.AttachFile, null, tint = P.accent)
                Text(t("Add attachment"), color = P.accent)
            }
        }
    }
    removing?.let { f ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(t("Remove {name}?", "name" to f.name)) },
            text = { Text(t("It's taken off this item on all your devices.")) },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    model.act("file/${f.id}") { model.call { it.removeFile(ref.account, ref.vault, ref.item, f.id) }; model.reload() }
                }) { Text(t("Remove"), color = P.danger) }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text(t("Cancel")) } },
        )
    }
}

/** Core's safe name is cut by characters; Android file names are limited to 255 bytes. Keeps the extension. */
fun diskName(name: String): String {
    if (name.toByteArray().size <= 200) return name
    val ext = name.substringAfterLast('.', "").take(16).let { if (it.isEmpty()) "" else ".$it" }
    var base = name.removeSuffix(ext)
    while ((base + ext).toByteArray().size > 200) base = base.dropLast(if (base.length > 1 && base[base.length - 2].isHighSurrogate()) 2 else 1)
    return base + ext
}

/** A picked file's name and bytes (attachments are capped at 64 MB by the server). */
fun readUri(context: Context, uri: Uri): Pair<String, ByteArray> {
    val name = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) c.getString(0) else null
    } ?: "attachment"
    val max = maxAttachment().toInt()
    // Read at most one byte past the limit, so a huge (or unknown-size) file never fills memory.
    val bytes = context.contentResolver.openInputStream(uri)?.use { input ->
        val out = java.io.ByteArrayOutputStream()
        val buf = ByteArray(64 * 1024)
        while (out.size() <= max) {
            val n = input.read(buf)
            if (n < 0) break
            out.write(buf, 0, n)
        }
        out.toByteArray()
    } ?: throw UserError(t("Couldn't read that file."))
    if (bytes.size > max) throw UserError(t("Attachments can be up to 64 MB."))
    return name to bytes
}

/** Decrypt into a fresh folder in the cache (wiped on lock and sign-out) and hand it to another app. */
private suspend fun shareFile(context: Context, ref: ItemRef, f: FileData, action: String) {
    val model = context.model
    val bytes = model.call { it.downloadFile(ref.account, ref.vault, ref.item, f.id) }
    if (model.locked) return // locked while downloading: nothing goes on disk
    val file = withContext(Dispatchers.IO) {
        val dir = File(context.cacheDir, "open/${UUID.randomUUID()}").apply { mkdirs() }
        File(dir, diskName(f.name)).apply { writeBytes(bytes) }
    }
    if (model.locked) return model.wipeCache()
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
    val type = context.contentResolver.getType(uri) ?: "application/octet-stream"
    val intent = Intent(action).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    if (action == Intent.ACTION_SEND) intent.setType(type).putExtra(Intent.EXTRA_STREAM, uri) else intent.setDataAndType(uri, type)
    model.external = true
    runCatching { context.startActivity(Intent.createChooser(intent, null)) }
}

@Composable
private fun MoveSheet(ref: ItemRef, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    val targets = model.vaults.filter { it.role != null && it.role != Role.READER && !(it.accountId == ref.account && it.id == ref.vault) }
    MoveDialog(targets, onDismiss) { v ->
        onDismiss()
        model.act("move/${ref.key}") {
            val nid = model.call { it.moveItem(ref.account, ref.vault, ref.item, v.accountId, v.id) }
            model.stack.removeAll { it is Route.Item && it.ref == ref }
            model.reload()
            model.push(Route.Item(ItemRef(v.accountId, v.id, nid)))
            model.flash(t("Moved to {vault}", "vault" to vaultName(v.name)))
        }
    }
}

/** *Move to vault*: the vaults to choose from, each with its account when there are several. */
@Composable
fun MoveDialog(targets: List<VaultInfo>, onDismiss: () -> Unit, onPick: (VaultInfo) -> Unit) {
    val model = LocalContext.current.model
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(t("Move to vault")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                if (targets.isEmpty()) Text(t("There’s no other vault you can move it to."), color = P.muted)
                targets.forEach { v ->
                    Row(Modifier.fillMaxWidth().clickable { onPick(v) }.heightIn(min = 52.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column {
                            Text(vaultName(v.name), color = P.fg)
                            if (model.accounts.size > 1) model.account(v.accountId)?.let { Text(accountLabel(it.server, it.username), color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr)) }
                        }
                    }
                    HorizontalDivider(color = P.line)
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(t("Cancel")) } },
    )
}
