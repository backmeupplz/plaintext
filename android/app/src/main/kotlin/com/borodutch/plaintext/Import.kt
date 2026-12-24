package com.borodutch.plaintext

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role as SemanticsRole
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.credentials.providerevents.ProviderEventsManager
import androidx.credentials.providerevents.exception.ImportCredentialsCancellationException
import androidx.credentials.providerevents.exception.ImportCredentialsException
import androidx.credentials.providerevents.exception.ImportCredentialsNoExportOptionException
import androidx.credentials.providerevents.transfer.CredentialTypes
import androidx.credentials.providerevents.transfer.ImportCredentialsRequest
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.plaintext_ffi.ImportFormat
import uniffi.plaintext_ffi.ImportListener
import uniffi.plaintext_ffi.ImportPart
import uniffi.plaintext_ffi.ImportResult
import uniffi.plaintext_ffi.ImportStage
import uniffi.plaintext_ffi.ImportStep
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.VaultInfo

// Import as the Linux and Windows apps have it (UI.md "Import on Linux, Windows and in the web app"): the file is read
// first and shown with where each of its vaults goes, then one bar while it imports, which asks before it stops.

/**
 * An import's latest step, set on the import's thread for the screen to show, and whether to stop it. It never
 * calls back into the core (which waits for the import) and never throws.
 */
class ImportWatch : ImportListener {
    @Volatile var step: ImportStep? = null
        private set
    @Volatile var stopping = false
        private set
    /** Stop after the item it's on; what it saved still syncs. */
    fun stop() { stopping = true }
    override fun progress(step: ImportStep): Boolean { this.step = step; return !stopping }
}

/** Where a part of the file goes: a vault we have, one the import makes, or the default vault when this phone can't name it. */
enum class ImportTo { HAVE, NEW, DEFAULT }

/** Where an import puts things, for its last step. */
data class ImportDestination(val name: String, val items: Long, val attachments: Long, val bytes: Long, val to: ImportTo)

/** Bigger isn't an export (the Linux and Windows apps' limit too). */
const val IMPORT_MAX = 1L shl 30

/** A source vault that gets a vault of its own name: not "Personal" or unnamed ones, which go to the default vault. */
fun namedPart(p: ImportPart) = p.name.isNotEmpty() && !sameName(p.name, "personal")

/** The same name but for ASCII case, as the import matches vault names (so "Ärzte" and "ärzte" are two). */
fun sameName(a: String, b: String) = a.length == b.length && a.indices.all { i ->
    val (x, y) = a[i] to b[i]
    x == y || (x in 'A'..'Z' || x in 'a'..'z') && (x.code or 0x20) == (y.code or 0x20)
}

/** "1,252" in the app's language. */
fun grouped(n: Long): String =
    java.text.NumberFormat.getIntegerInstance(L10n.res?.configuration?.locales?.get(0) ?: java.util.Locale.getDefault()).format(n)

/** "300 items, 4 attachments (24 MB)"; [size] words a byte count. */
fun importCounts(items: Long, attachments: Long, bytes: Long, size: (Long) -> String): String {
    val i = t("{n} items", "n" to items)
    return if (attachments == 0L) i else t("{items}, {n} attachments ({size})", "items" to i, "n" to attachments, "size" to size(bytes))
}

/** The vaults an import into vaults of the same names makes, each once (as the import does). */
fun newVaults(parts: List<ImportPart>): List<String> {
    val names = mutableListOf<String>()
    for (p in parts) if (p.vault == null && namedPart(p) && names.none { sameName(it, p.name) }) names += p.name
    return names
}

/** "Work", "Work and Family", "Work, Family and Shared". */
fun andList(names: List<String>): String = when (names.size) {
    0 -> ""
    1 -> names[0]
    else -> t("{names} and {last}", "names" to names.dropLast(1).joinToString(", "), "last" to names.last())
}

/** The Import button's words: what pressing it does. */
fun importButton(newVaults: Int, into: String?): String = when {
    into != null -> t("Import into {name}", "name" to into)
    newVaults == 0 -> t("Import")
    else -> t("Create {n} vaults and import", "n" to newVaults)
}

/** A part's line: its counts and where it goes. */
fun importGoes(p: ImportPart, name: String, to: ImportTo, size: (Long) -> String): String {
    val counts = importCounts(p.items.toLong(), p.attachments.toLong(), p.bytes.toLong(), size)
    return when (to) {
        ImportTo.NEW -> t("{counts} → new vault {name}", "counts" to counts, "name" to name)
        ImportTo.DEFAULT -> t("{counts} → your default vault", "counts" to counts)
        ImportTo.HAVE -> t("{counts} → your vault {name}", "counts" to counts, "name" to name)
    }
}

/** The parts gathered by where they go, as the end lists them. */
fun gather(parts: List<ImportPart>, dest: (ImportPart) -> Pair<String, ImportTo>): List<ImportDestination> {
    val out = mutableListOf<ImportDestination>()
    for (p in parts) {
        val (name, to) = dest(p)
        val i = out.indexOfFirst { it.to == to && sameName(it.name, name) }
        if (i < 0) out += ImportDestination(name, p.items.toLong(), p.attachments.toLong(), p.bytes.toLong(), to)
        else out[i] = out[i].let { it.copy(items = it.items + p.items.toLong(), attachments = it.attachments + p.attachments.toLong(), bytes = it.bytes + p.bytes.toLong()) }
    }
    return out
}

/**
 * How far an import is, 0 to 1. Each stage with anything to do gets a share of the bar (the uploads and the pushes,
 * the slow parts, the most), filled as its count goes. [vaults], [attachments]: whether it makes any, has any.
 */
fun importFraction(s: ImportStep, vaults: Boolean, attachments: Boolean): Float {
    val weights = floatArrayOf(if (vaults) 1f else 0f, 1f, if (attachments) 6f else 0f, 3f)
    val i = s.stage.ordinal
    val part = when {
        s.stage == ImportStage.ATTACHMENTS && s.bytesTotal > 0u -> s.bytes.toFloat() / s.bytesTotal.toFloat()
        s.total == 0u -> 1f
        else -> s.done.toFloat() / s.total.toFloat()
    }
    return (weights.take(i).sum() + weights[i] * part.coerceAtMost(1f)) / weights.sum()
}

/** "Saving items 412 of 1,252", "Uploading attachments 3 of 17 (24 MB of 130 MB)", "Syncing Work…". */
fun importStatus(s: ImportStep, size: (Long) -> String): String = when (s.stage) {
    ImportStage.VAULTS -> t("Making vaults…")
    ImportStage.ITEMS -> t("Saving items {done} of {total}", "done" to grouped(s.done.toLong()), "total" to grouped(s.total.toLong()))
    ImportStage.ATTACHMENTS -> t(
        "Uploading attachments {done} of {total} ({size} of {total_size})",
        "done" to grouped(s.done.toLong()), "total" to grouped(s.total.toLong()), "size" to size(s.bytes.toLong()), "total_size" to size(s.bytesTotal.toLong()),
    )
    ImportStage.SYNC -> if (s.vault.isEmpty()) t("Syncing…") else t("Syncing {name}…", "name" to vaultName(s.vault))
}

/** What a stopped import says: what it made, and whether importing the file again is safe. */
fun importStopped(items: Long, made: List<String>): String {
    val text = mutableListOf(if (items == 0L) t("Nothing was imported.") else t("They're in your vaults."))
    if (made.size == 1) text += t("It made the vault {name}.", "name" to made[0])
    else if (made.size > 1) text += t("It made the vaults {names}.", "names" to andList(made))
    text += if (items == 0L) t("You can import this file again.")
    else t("Importing this file again would add them twice: add what's missing by hand, or delete what was imported and import it again.")
    return text.joinToString(" ")
}

/** The picked file's name, as the summary shows it. */
fun importFileName(context: Context, uri: Uri): String =
    runCatching { context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c -> if (c.moveToFirst()) c.getString(0) else null } }.getOrNull() ?: ""

/** The file to import, whole; what to say instead when it can't be read or is too big to be an export. Blocking. */
fun readImport(context: Context, uri: Uri): ByteArray {
    val tooBig = t("That file is over 1 GB, too big to be an export. Check that you picked the right one.")
    // Its size, when the provider says, so the bytes are read into one buffer that's wiped after.
    val size = runCatching { context.contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c -> if (c.moveToFirst() && !c.isNull(0)) c.getLong(0) else null } }.getOrNull()
    if (size != null && size > IMPORT_MAX) throw UserError(tooBig)
    var out: WipedBytes? = null
    val buf = ByteArray(64 * 1024)
    try {
        val o = WipedBytes((size ?: 0L).coerceAtLeast(0).toInt() + 1).also { out = it }
        context.contentResolver.openInputStream(uri)?.use { input ->
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                o.write(buf, 0, n)
                // Read one buffer past the limit at most, so a huge file never fills memory.
                if (o.size() > IMPORT_MAX) throw UserError(tooBig)
            }
        } ?: throw java.io.IOException()
        return o.toByteArray()
    } catch (e: UserError) {
        throw e
    } catch (_: OutOfMemoryError) {
        // A phone's memory runs out well before the limit: said, not a crash.
        throw UserError(t("Couldn’t read that file. Check that you can open it, then try again."))
    } catch (_: Exception) {
        throw UserError(t("Couldn’t read that file. Check that you can open it, then try again."))
    } finally {
        out?.wipe()
        buf.fill(0)
    }
}

/** A byte stream whose buffer can be wiped: the file's passwords are in it too.
 *  ponytail: when the provider gives no size, the smaller buffers it outgrew aren't wiped. */
private class WipedBytes(size: Int) : java.io.ByteArrayOutputStream(size) {
    fun wipe() = buf.fill(0)
}

/** What's in the picked file, before anything is written: its parts, and where Into starts ([start], the vault in view). */
data class ImportPreview(
    val account: String, val format: ImportFormat, val uri: Uri, val file: String, val parts: List<ImportPart>,
    /** The vault in view, when it takes items; else the one in view's name when it can only be viewed. */
    val start: String?, val viewOnly: String?,
)

/** An import on its way: what the screen needs to show it, and its outcome once it's done. */
class ImportRun(val format: ImportFormat, val outs: List<ImportDestination>, val makes: Boolean, val attachments: Boolean) {
    val watch = ImportWatch()
    var stopping by mutableStateOf(false)
    var result by mutableStateOf<ImportResult?>(null)
    /** What to say instead of a result: the file couldn't be read again, or the import failed. */
    var failed by mutableStateOf<String?>(null)
    val finished get() = result != null || failed != null
}

/**
 * The Import screen's state, kept in the model rather than on the screen: the rail can leave the screen mid-import,
 * and coming back shows the import where it is.
 */
class ImportFlow {
    var format by mutableStateOf(ImportFormat.ONE_PUX)
    var account by mutableStateOf("")
    var reading by mutableStateOf(false)
    var error by mutableStateOf<String?>(null)
    var preview by mutableStateOf<ImportPreview?>(null)
    /** Into: vaults of the same names, or [into] (a vault id). */
    var same by mutableStateOf(true)
    var into by mutableStateOf<String?>(null)
    var run by mutableStateOf<ImportRun?>(null)
    /** The vault in view when Import was opened from the item list, where Into starts. */
    var shown: Filter.Vault? = null
    /** Bumped by [reset]: a file still being read for the steps before it is dropped. */
    var generation = 0
        private set

    /** Back to the first step, or to the import still running (its progress shows instead), with nothing from a file. */
    fun reset(account: String, shown: Filter.Vault? = null) {
        generation++
        preview = null; error = null; reading = false
        this.shown = shown
        if (run?.finished == false) return
        run = null
        this.account = account
    }
}

/** The vaults of [account] that take items, in the model's order. */
private fun Model.writable(account: String): List<VaultInfo> = vaults.filter { it.accountId == account && it.role != null && it.role != Role.READER }

/** 1Password (.1pux), Bitwarden (.json, .zip), CSV or Credential Exchange, parsed by the Rust importers, or straight from another app through Credential Exchange. */
@Composable
fun ImportScreen() {
    val model = LocalContext.current.model
    val flow = model.imports
    val run = flow.run
    val preview = flow.preview
    when {
        run?.finished == true -> ImportReport(flow, run)
        run != null -> ImportRunning(run)
        preview != null -> ImportSummary(flow, preview)
        else -> ImportChoose(flow)
    }
}

/** The first step: the format (and account), then the file. */
@Composable
private fun ImportChoose(flow: ImportFlow) {
    val context = LocalContext.current
    val model = context.model
    // Signed out of meanwhile: the first one.
    val account = flow.account.takeIf { a -> model.accounts.any { it.id == a } } ?: model.accounts.firstOrNull()?.id ?: ""
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        val (f, a, e) = Triple(flow.format, account, model.epoch)
        val g = flow.generation
        // Into starts on the vault in view, when it takes items; one only viewed is named.
        val shown = flow.shown?.takeIf { it.account == a }
        val start = shown?.id?.takeIf { id -> model.writable(a).any { it.id == id } }
        val viewOnly = if (shown != null && start == null) model.vault(a, shown.id)?.name else null
        flow.reading = true
        flow.error = null
        model.act {
            try {
                val (file, parts) = model.call { c ->
                    val bytes = readImport(context, uri)
                    try { importFileName(context, uri) to c.importPreview(a, f, bytes) } finally { bytes.fill(0) }
                }
                // Not after a lock meanwhile, or once the screen started afresh.
                if (model.epoch != e || flow.generation != g) return@act
                val vaults = model.writable(a)
                flow.into = (start ?: vaults.firstOrNull { it.isDefault }?.id) ?: vaults.firstOrNull()?.id
                flow.same = true
                flow.preview = ImportPreview(a, f, uri, file, parts, start, viewOnly)
            } catch (x: Exception) {
                if (model.epoch == e && flow.generation == g) flow.error = errorText(x)
            } finally { if (flow.generation == g) flow.reading = false }
        }
    }
    val lockedMidImport = t("Plaintext locked before the other app's items could be imported. Choose Import from another app again.")
    // Another password manager on this phone hands its items over through the system's sheet, passkeys included.
    fun fromApp() {
        flow.reading = true
        flow.error = null
        val (a, g) = account to flow.generation
        model.external = true
        model.act {
            try {
                val request = ImportCredentialsRequest(
                    credentialTypes = setOf(
                        CredentialTypes.CREDENTIAL_TYPE_BASIC_AUTH, CredentialTypes.CREDENTIAL_TYPE_PUBLIC_KEY, CredentialTypes.CREDENTIAL_TYPE_TOTP,
                        CredentialTypes.CREDENTIAL_TYPE_NOTE, CredentialTypes.CREDENTIAL_TYPE_CREDIT_CARD, CredentialTypes.CREDENTIAL_TYPE_ADDRESS,
                        CredentialTypes.CREDENTIAL_TYPE_PERSON_NAME, CredentialTypes.CREDENTIAL_TYPE_API_KEY, CredentialTypes.CREDENTIAL_TYPE_SSH_KEY,
                        CredentialTypes.CREDENTIAL_TYPE_WIFI, CredentialTypes.CREDENTIAL_TYPE_CUSTOM_FIELDS, CredentialTypes.CREDENTIAL_TYPE_GENERATED_PASSWORD,
                        CredentialTypes.CREDENTIAL_TYPE_PASSPORT, CredentialTypes.CREDENTIAL_TYPE_DRIVERS_LICENSE, CredentialTypes.CREDENTIAL_TYPE_IDENTITY_DOCUMENT,
                    ),
                    knownExtensions = emptySet(),
                )
                // Back from the other app (or never left): resuming clears it too, but a failure that shows no UI doesn't resume.
                val json = try { ProviderEventsManager.create(context).importCredentials(context, request).response.responseJson } finally { model.external = false }
                // The other app's steps can outlast auto-lock: import after the unlock rather than drop the transfer.
                // The result goes to the main toast and banner, since this screen may be gone by then (locked, or left mid-import).
                // ponytail: the JSON waits in memory while locked (10 minutes at most); a String can't be wiped anyway.
                if (model.locked && withTimeoutOrNull(10 * 60_000L) { snapshotFlow { model.locked }.first { !it } } == null) {
                    model.warn(lockedMidImport)
                    return@act
                }
                val bytes = json.toByteArray()
                val r = try {
                    model.call { it.importItems(a, ImportFormat.CXF, bytes, null) }
                } catch (e: Exception) {
                    // The transfer is spent: the other app has to hand its items over again.
                    // A lock mid-import: show() says nothing about it then, but the transfer is lost all the same.
                    if (e is PlaintextException.Locked && model.locked) model.warn(lockedMidImport)
                    else model.show(e, t("Choose Import from another app again."))
                    return@act
                } finally { bytes.fill(0) }
                model.flash(t("Imported {n} items.", "n" to r.items.toInt()))
                r.warning?.let { model.say(t(it)) }
                model.reload()
            } catch (_: ImportCredentialsCancellationException) {
            } catch (_: ImportCredentialsNoExportOptionException) {
                flow.error = t("No app on this phone offers its passwords for import. Update your old password manager, or export a file from it and choose its format above.")
            } catch (_: ImportCredentialsException) {
                // On the main screen: the person may have stayed in the other app past auto-lock, which closes this one.
                model.say(t("Credential Exchange isn't available right now. Try again, or export a file from your old password manager and import it here."))
            } catch (e: Exception) {
                model.show(e)
            } finally { if (flow.generation == g) flow.reading = false }
        }
    }
    Screen(t("Import"), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(t("From"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            Group {
                ChoiceRow(t("Format"), flow.format.ordinal, listOf(0 to t("1Password (.1pux)"), 1 to t("Bitwarden (.json, .zip)"), 2 to t("CSV (Chrome, Firefox, Safari, others)"), 3 to t("Credential Exchange (.json)"))) { flow.format = ImportFormat.entries[it] }
                if (model.accounts.size > 1) {
                    ChoiceRow(t("Account"), model.accounts.indexOfFirst { it.id == account }, model.accounts.mapIndexed { i, a -> i to accountLabel(a.server, a.username) }) { flow.account = model.accounts[it].id }
                }
            }
            Text(t("Plaintext reads the file first and shows what's in it before importing anything. From KeePass or KeePassXC, export a CSV file."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            Note(t("Export unencrypted from your old password manager, import here, then delete the export file."))
            PrimaryButton(t("Choose file…"), { model.external = true; pick.launch(arrayOf("*/*")) }, busy = flow.reading, enabled = account.isNotEmpty())
            // Credential Exchange runs in Google Play services: the build without Google's libraries has no way in.
            if (BuildConfig.PLAY) {
                Text(t("From another app"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                Text(t("Password managers that support Credential Exchange, such as 1Password, Bitwarden and Google Password Manager, can move your passwords and passkeys here directly, without an export file. Items go into your default vault."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                SecondaryButton(t("Import from another app"), { fromApp() }, enabled = !flow.reading && account.isNotEmpty())
            }
            ErrorNote(flow.error)
            Spacer(Modifier.size(8.dp))
        }
    }
}

/** The file's vaults, with their counts and where each goes, before anything is written. */
@Composable
private fun ImportSummary(flow: ImportFlow, p: ImportPreview) {
    val context = LocalContext.current
    val model = context.model
    val size = { b: Long -> android.text.format.Formatter.formatShortFileSize(context, b) }
    val a = p.account
    val vaults = model.writable(a)
    val named = p.parts.any(::namedPart)
    val made = newVaults(p.parts)
    val files = p.parts.sumOf { it.attachments.toLong() }
    // The chosen vault, when everything goes into one.
    val fallback = vaults.firstOrNull { it.isDefault } ?: vaults.firstOrNull()
    val chosen = if (named && flow.same) null else vaults.firstOrNull { it.id == flow.into } ?: fallback
    fun dest(part: ImportPart): Pair<String, ImportTo> = when {
        chosen != null -> vaultName(chosen.name) to ImportTo.HAVE
        part.vault != null -> (model.vault(a, part.vault ?: "")?.let { vaultName(it.name) } ?: t("your vault")) to ImportTo.HAVE
        !namedPart(part) -> t("Your default vault") to ImportTo.DEFAULT
        else -> part.name to ImportTo.NEW
    }
    val back = { flow.preview = null }
    BackHandler(onBack = back)
    Screen(t("Import"), onBack = back) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val items = p.parts.sumOf { it.items.toLong() }
            val bytes = p.parts.sumOf { it.bytes.toLong() }
            Text(t("{counts} in {file}", "counts" to importCounts(items, files, bytes, size), "file" to p.file), fontWeight = FontWeight.SemiBold)
            val into = @Composable { title: String ->
                ChoiceRow(title, vaults.indexOfFirst { it.id == (chosen?.id ?: flow.into) }.takeIf { it >= 0 } ?: vaults.indexOf(fallback).coerceAtLeast(0), vaults.mapIndexed { i, v -> i to vaultName(v.name) }) {
                    // Picking a vault picks that choice too.
                    flow.into = vaults[it].id
                    flow.same = false
                }
            }
            if (named) {
                Group {
                    p.parts.forEach { part ->
                        val (name, to) = dest(part)
                        Column(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 12.dp, vertical = 8.dp)) {
                            Text(part.name.ifEmpty { t("Without a vault") })
                            Text(importGoes(part, name, to, size), color = P.muted, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
                Text(t("Where it goes"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                Group {
                    Choice(flow.same, { flow.same = true }) {
                        Text(t("Vaults with the same names"))
                        if (made.isNotEmpty()) Text(t("Makes {names}", "names" to andList(made)), color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(start = 4.dp)) {
                        RadioButton(!flow.same, { flow.same = false })
                        Box(Modifier.weight(1f)) { into(t("Put everything into")) }
                    }
                }
            } else {
                Group { into(t("Into")) }
                if (p.viewOnly != null) {
                    val name = vaultName(p.viewOnly)
                    Text(
                        fallback?.let { t("You can only view {name}, so Into starts on {vault}.", "name" to name, "vault" to vaultName(it.name)) }
                            ?: t("You can only view {name}, so Into starts on your default vault.", "name" to name),
                        color = P.muted, style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
            PrimaryButton(importButton(if (chosen == null) made.size else 0, chosen?.let { vaultName(it.name) }), {
                if ("import" in model.running) { model.flash(t("Still importing the last file")); return@PrimaryButton }
                val outs = gather(p.parts, ::dest)
                model.import(a, p.format, p.uri, chosen?.id, ImportRun(p.format, outs, chosen == null && made.isNotEmpty(), files > 0))
            }, enabled = vaults.isNotEmpty())
            Spacer(Modifier.size(8.dp))
        }
    }
}

/** One of a few choices: a radio button and its words, the whole row tappable. */
@Composable
fun Choice(selected: Boolean, onClick: () -> Unit, content: @Composable () -> Unit) {
    Row(
        Modifier.fillMaxWidth().selectable(selected, onClick = onClick, role = SemanticsRole.RadioButton).heightIn(min = 56.dp).padding(horizontal = 4.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected, onClick)
        Column(Modifier.padding(start = 12.dp)) { content() }
    }
}

/** The import itself: a bar and what it's doing until it's done, then what it did. Back meanwhile asks whether to stop. */
@Composable
private fun ImportRunning(run: ImportRun) {
    val context = LocalContext.current
    val size = { b: Long -> android.text.format.Formatter.formatShortFileSize(context, b) }
    var asking by remember { mutableStateOf(false) }
    val ask = { if (!run.stopping) asking = true }
    BackHandler(onBack = ask)
    // The screen turning off locks the app, which would cut a long import's sync short: kept on while the bar shows.
    val view = LocalView.current
    DisposableEffect(view) {
        view.keepScreenOn = true
        onDispose { view.keepScreenOn = false }
    }
    // The bar follows the import ten times a second, while it shows.
    val step by produceState(run.watch.step, run) {
        while (true) { value = run.watch.step; delay(100) }
    }
    Screen(t("Import"), onBack = ask, close = true) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val s = step
            Text(
                when {
                    run.stopping -> t("Stopping after this item…")
                    s != null -> importStatus(s, size)
                    run.makes -> t("Making vaults…")
                    else -> t("Importing…")
                },
                fontWeight = FontWeight.SemiBold,
            )
            LinearProgressIndicator({ s?.let { importFraction(it, run.makes, run.attachments) } ?: 0f }, Modifier.fillMaxWidth())
            Text(t("Keep Plaintext open until it's done."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            if (!run.stopping) SecondaryButton(t("Stop importing"), ask)
        }
    }
    if (asking) AlertDialog(
        onDismissRequest = { asking = false },
        title = { Text(t("Stop importing?")) },
        text = { Text(t("It stops after the item it's on. What it imported by then stays in your vaults, so importing this file again would add those items twice.")) },
        confirmButton = {
            TextButton({
                asking = false
                run.watch.stop()
                run.stopping = true
            }) { Text(t("Stop"), color = P.danger) }
        },
        dismissButton = { TextButton({ asking = false }) { Text(t("Keep importing")) } },
    )
}

/** What an import did: what went where (unless it stopped), and what it left out. */
@Composable
private fun ImportReport(flow: ImportFlow, run: ImportRun) {
    val context = LocalContext.current
    val model = context.model
    val size = { b: Long -> android.text.format.Formatter.formatShortFileSize(context, b) }
    val done = { flow.reset(flow.account); model.pop() }
    BackHandler(onBack = done)
    val r = run.result
    Screen(t("Import"), onBack = done) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val title = MaterialTheme.typography.titleLarge
            when {
                r == null -> {
                    Text(t("Couldn't import"), style = title)
                    Text(run.failed ?: "")
                }
                r.stopped -> {
                    Text(t("Stopped after {done} of {n} items", "done" to grouped(r.items.toLong()), "n" to run.outs.sumOf { it.items }), style = title)
                    Text(importStopped(r.items.toLong(), run.outs.filter { it.to == ImportTo.NEW }.map { it.name }))
                }
                else -> {
                    Text(t("Imported {n} items.", "n" to r.items.toLong()), style = title)
                    Group {
                        run.outs.forEach { o ->
                            // After a failed upload the warning below says which attachments are missing, so no counts of them here.
                            val what = if (r.skipped > 0u) t("{n} items", "n" to o.items) else importCounts(o.items, o.attachments, o.bytes, size)
                            Column(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 12.dp, vertical = 8.dp)) {
                                Text(o.name)
                                Text(if (o.to == ImportTo.NEW) "$what · ${lower(t("New vault"))}" else what, color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                        }
                    }
                    if (run.format == ImportFormat.ONE_PUX) Text(
                        if (BuildConfig.PLAY) t("1Password's export file doesn't include passkeys. To bring them over, use Import from another app.")
                        else t("1Password's export file doesn't include passkeys."),
                        color = P.muted, style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
            r?.warning?.let { Note(t(it)) }
            PrimaryButton(t("Done"), done)
            Spacer(Modifier.size(8.dp))
        }
    }
}
