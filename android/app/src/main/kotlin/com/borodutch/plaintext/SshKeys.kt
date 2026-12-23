package com.borodutch.plaintext

import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.AutoFixHigh
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.SaveAlt
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.plaintext_ffi.ItemData
import uniffi.plaintext_ffi.SshImport
import uniffi.plaintext_ffi.SshKeyKind
import uniffi.plaintext_ffi.sshFile
import uniffi.plaintext_ffi.sshGenerate
import uniffi.plaintext_ffi.sshImport
import uniffi.plaintext_ffi.sshShown

/** *Generate key* and *Import key* under a private key's field in the editor (DESIGN "SSH keys"); [now] is the
 *  field's private key, and [onKey] gets that from when they were pressed and the new one, for `sshFill`. [scope]
 *  outlives these buttons, which are drawn anew while a key is made when a field above them goes or the screen folds. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SshKeyTools(now: String, scope: CoroutineScope, making: Boolean, onMaking: (Boolean) -> Unit, onKey: (String, String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    var importing by remember { mutableStateOf(false) }
    // RSA takes a second or more: off the main thread, so the editor stays usable.
    fun make(kind: SshKeyKind) {
        open = false
        onMaking(true)
        scope.launch {
            try { onKey(now, withContext(Dispatchers.Default) { sshGenerate(kind) }) } finally { onMaking(false) }
        }
    }
    FlowRow {
        Box {
            val generating = t("Generating")
            TextButton(onClick = { open = true }, enabled = !making) {
                if (making) CircularProgressIndicator(Modifier.size(20.dp).semantics { contentDescription = generating }, strokeWidth = 2.dp) else Icon(Icons.Rounded.AutoFixHigh, null)
                Spacer(Modifier.size(6.dp))
                Text(t("Generate key"))
            }
            DropdownMenu(open, { open = false }) {
                DropdownMenuItem({ Text(t("Ed25519 (recommended)")) }, { make(SshKeyKind.ED25519) })
                DropdownMenuItem({ Text("RSA 3072") }, { make(SshKeyKind.RSA3072) })
                DropdownMenuItem({ Text("RSA 4096") }, { make(SshKeyKind.RSA4096) })
            }
        }
        TextButton(onClick = { importing = true }) { Icon(Icons.Rounded.Key, null); Spacer(Modifier.size(6.dp)); Text(t("Import key")) }
    }
    if (importing) ImportKeyDialog(now, { importing = false }) { importing = false; onKey(now, it) }
}

/** *Import key*: a private key pasted or from its file, and its passphrase once it turns out to have one. [now] is the
 *  field's: behind a passphrase, that's the one to open. */
@Composable
private fun ImportKeyDialog(now: String, onDismiss: () -> Unit, onKey: (String) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var pasted by remember { mutableStateOf("") }
    // The chosen file's text, instead of what's pasted.
    var file by remember { mutableStateOf(now.takeIf { sshImport(it, "") is SshImport.Passphrase }) }
    var locked by remember { mutableStateOf(file != null) }
    var passphrase by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    fun read(chosen: Uri? = null) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try {
                if (chosen != null) {
                    val text = withContext(Dispatchers.IO) { runCatching { readKeyFile(context, chosen) }.getOrNull() }
                    if (text == null) { error = t("Couldn’t read that file. Check that you can open it, then try again."); return@launch }
                    pasted = ""; locked = false; passphrase = ""; file = text
                }
                val (text, secret) = (file ?: pasted) to (if (locked) passphrase else "")
                // A passphrase is made slow to try.
                when (val r = withContext(Dispatchers.Default) { sshImport(text, secret) }) {
                    is SshImport.Key -> onKey(r.privateKey)
                    is SshImport.Passphrase -> { locked = true; if (r.wrong) error = t("That isn't this key's passphrase.") }
                    is SshImport.Refused -> error = t(r.why)
                }
            } finally { busy = false }
        }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> if (uri != null) read(uri) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(t("Import key")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(t("Paste the private key, or choose its file."))
                Field(
                    t("Private key"), pasted, { pasted = it; if (it.isNotEmpty()) { file = null; locked = false; passphrase = "" } },
                    Modifier.heightIn(max = 200.dp), kind = Input.Secret, singleLine = false,
                )
                TextButton(onClick = { context.model.external = true; pick.launch(arrayOf("*/*")) }, enabled = !busy) { Icon(Icons.Rounded.AttachFile, null); Spacer(Modifier.size(6.dp)); Text(t("Choose file…")) }
                if (locked) {
                    Field(t("Passphrase"), passphrase, { passphrase = it }, kind = Input.Password, onDone = { read() })
                    Text(t("This key has a passphrase. Plaintext uses it once, to open the key, and doesn't keep it."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                }
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(onClick = { read() }, enabled = !busy && (file ?: pasted).isNotBlank()) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(t("Import"))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(t("Cancel")) } },
    )
}

/** No key is a megabyte: the rest of a wrong file isn't read. */
private fun readKeyFile(context: Context, uri: Uri): String {
    val buf = ByteArray(1 shl 20)
    var n = 0
    context.contentResolver.openInputStream(uri)!!.use { while (n < buf.size) { val r = it.read(buf, n, buf.size - n); if (r < 0) break; n += r } }
    return String(buf, 0, n)
}

/** On an item's page: the public key and fingerprint worked out from its private key, where the item has none, and the
 *  key as a file. Nothing for an item without a private key that can be read. */
@Composable
fun SshKeyRows(data: ItemData) {
    val k = remember(data) { sshShown(data) } ?: return
    val context = LocalContext.current
    val model = context.model
    var asking by remember { mutableStateOf(false) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        model.act {
            val key = withContext(Dispatchers.Default) { sshFile(data) } ?: return@act
            withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri, "wt")?.use { it.write(key.toByteArray()) } } ?: throw UserError(t("Couldn't save the file there. Try another place."))
            model.flash(t("Saved {name}", "name" to k.fileName))
        }
    }
    Group {
        k.publicKey?.let { FieldRow(t("Public key"), it, secret = false, onLarge = null) }
        k.fingerprint?.let { FieldRow(t("Fingerprint"), it, secret = false, onLarge = null) }
        TextButton(onClick = { asking = true }, modifier = Modifier.padding(horizontal = 4.dp)) {
            Icon(Icons.Rounded.SaveAlt, null, tint = P.accent)
            Text(t("Save private key…"), color = P.accent, modifier = Modifier.padding(start = 8.dp))
        }
    }
    if (asking) AlertDialog(
        onDismissRequest = { asking = false },
        title = { Text(t("Save the private key as a file?")) },
        text = { Text(t("The file has no passphrase, so anyone who opens it can use the key. The copy in Plaintext stays encrypted.")) },
        confirmButton = { TextButton(onClick = { asking = false; model.external = true; save.launch(k.fileName) }) { Text(t("Save file…")) } },
        dismissButton = { TextButton(onClick = { asking = false }) { Text(t("Cancel")) } },
    )
}
