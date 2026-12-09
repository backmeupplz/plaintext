package com.borodutch.plaintext

import android.app.Activity
import android.util.Log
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
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Nfc
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.yubico.yubikit.android.YubiKitManager
import com.yubico.yubikit.android.transport.nfc.NfcConfiguration
import com.yubico.yubikit.android.transport.nfc.NfcYubiKeyDevice
import com.yubico.yubikit.android.transport.usb.DeviceFilter
import com.yubico.yubikit.android.transport.usb.UsbConfiguration
import com.yubico.yubikit.core.YubiKeyDevice
import com.yubico.yubikit.core.fido.CtapException
import com.yubico.yubikit.core.fido.FidoConnection
import com.yubico.yubikit.core.smartcard.SmartCardConnection
import com.yubico.yubikit.fido.client.ClientError
import com.yubico.yubikit.fido.client.Ctap2Client
import com.yubico.yubikit.fido.client.PinRequiredClientError
import com.yubico.yubikit.fido.ctap.Ctap2Session
import com.yubico.yubikit.fido.webauthn.AuthenticatorSelectionCriteria
import com.yubico.yubikit.fido.webauthn.PublicKeyCredentialCreationOptions
import com.yubico.yubikit.fido.webauthn.PublicKeyCredentialDescriptor
import com.yubico.yubikit.fido.webauthn.PublicKeyCredentialParameters
import com.yubico.yubikit.fido.webauthn.PublicKeyCredentialRequestOptions
import com.yubico.yubikit.fido.webauthn.PublicKeyCredentialRpEntity
import com.yubico.yubikit.fido.webauthn.PublicKeyCredentialUserEntity
import com.yubico.yubikit.fido.webauthn.UserVerificationRequirement
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.plaintext_ffi.PlaintextApp
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.SigninKeyAnswer
import uniffi.plaintext_ffi.SigninKeyData
import uniffi.plaintext_ffi.SigninKeyProof
import uniffi.plaintext_ffi.SigninKeyRequest
import uniffi.plaintext_ffi.SigninKeysData

/*
 * Security keys for signing in (DESIGN "Signing in with a security key"), added from the phone itself. The app asks
 * the key over NFC or USB (CTAP, through Yubico's yubikit, which needs no Play Services) and names the server's host
 * as the RP ID, as the CLI does; Rust builds the clientDataJSON a browser there would. Signing in still goes through
 * the server's approval page.
 */

/** One CTAP conversation with the key that was tapped or plugged in. Blocks: call off the main thread. */
private class Ctap(device: YubiKeyDevice) : AutoCloseable {
    private val fido = device.supportsConnection(FidoConnection::class.java)
    private val connection = if (fido) device.openConnection(FidoConnection::class.java) else device.openConnection(SmartCardConnection::class.java)
    private val session = if (fido) Ctap2Session(connection as FidoConnection) else Ctap2Session(connection as SmartCardConnection)

    // yubikit's own WebAuthn client picks the PIN protocol, the token and its permissions, or a fingerprint on a
    // YubiKey Bio; its ctap* calls take the clientDataHash Rust made, so no clientDataJSON is built here.
    private class Client(s: Ctap2Session) : Ctap2Client(s) {
        fun make(hash: ByteArray, o: PublicKeyCredentialCreationOptions, rpId: String, pin: CharArray?) = ctapMakeCredential(hash, o, rpId, pin, null, null).first
        fun get(hash: ByteArray, o: PublicKeyCredentialRequestOptions, rpId: String, pin: CharArray?) = ctapGetAssertions(hash, o, rpId, pin, null).first().first
    }
    private val client = Client(session)

    override fun close() = connection.close()

    /** A new credential for `r` (its PIN, or a fingerprint, if it has one, and a touch): its authenticatorData. */
    fun register(r: SigninKeyRequest, exclude: List<ByteArray>, pin: String): ByteArray = client.make(
        r.clientDataHash,
        PublicKeyCredentialCreationOptions(
            PublicKeyCredentialRpEntity(r.rpId, r.rpId),
            PublicKeyCredentialUserEntity(r.userName, r.userId, r.userName),
            r.clientDataHash, // the real challenge is inside the hash; this one isn't sent
            listOf(PublicKeyCredentialParameters("public-key", -7), PublicKeyCredentialParameters("public-key", -8)), // ES256, EdDSA
            null,
            exclude.map { PublicKeyCredentialDescriptor("public-key", it) },
            AuthenticatorSelectionCriteria(null, "discouraged", UserVerificationRequirement.PREFERRED),
            "none",
            null,
        ),
        r.rpId,
        pin.ifEmpty { null }?.toCharArray(),
    ).authenticatorData

    /** The new credential's answer to `p` (a touch): authenticatorData and signature. No PIN, unless the key wants
     *  it for every use (alwaysUv), as signing in on the CLI does. */
    fun prove(rpId: String, p: SigninKeyProof, pin: String): Pair<ByteArray, ByteArray> {
        val o = PublicKeyCredentialRequestOptions(p.clientDataHash, null, rpId, listOf(PublicKeyCredentialDescriptor("public-key", p.credentialId)), UserVerificationRequirement.DISCOURAGED, null)
        val a = try {
            client.get(p.clientDataHash, o, rpId, null)
        } catch (e: ClientError) {
            val needsPin = e is PinRequiredClientError || (e.cause as? CtapException)?.ctapError == CtapException.ERR_PUAT_REQUIRED
            if (!needsPin || pin.isEmpty()) throw e
            client.get(p.clientDataHash, o, rpId, pin.toCharArray())
        }
        return a.authenticatorData to a.signature
    }
}

/** What went wrong with the key, worded for people; `retry`: holding it to the phone again may work. */
private fun keyError(e: Throwable): Pair<String, Boolean> = when (e) {
    is UserError, is PlaintextException -> errorText(e) to false
    is PinRequiredClientError -> "This key has a PIN. Type it, then try again." to false
    is ClientError -> (e.cause as? CtapException)?.let { keyError(it) } ?: ("Couldn't use this key (${e.errorCode}: ${e.message ?: e.cause?.message}). Try again." to true)
    is CtapException -> when (e.ctapError) {
        CtapException.ERR_PIN_INVALID -> "That PIN is wrong. Check it, then try again." to false
        CtapException.ERR_PIN_AUTH_BLOCKED -> "Too many wrong PINs in a row. Take the key away or unplug it, then try again." to false
        CtapException.ERR_PIN_BLOCKED -> "This key's PIN is blocked after too many wrong tries. Resetting its FIDO2 app (with Yubico Authenticator, say) unblocks it, but erases its other FIDO2 logins." to false
        CtapException.ERR_PUAT_REQUIRED -> "This key needs its PIN. Type it, then try again." to false
        CtapException.ERR_CREDENTIAL_EXCLUDED -> "This key is already added to this account." to false
        CtapException.ERR_USER_ACTION_TIMEOUT, CtapException.ERR_ACTION_TIMEOUT -> "The key wasn't touched in time. Try again." to true
        CtapException.ERR_OPERATION_DENIED -> "The key declined. Try again." to true
        else -> "The key refused (${e.message}). Try again." to true
    }
    is IOException -> "The key was taken away too soon. Hold it to the phone until this says it's done, or plug it in again." to true
    else -> "Couldn't use this key: ${e.message ?: e.javaClass.simpleName}" to true
}

/**
 * The account's security keys for signing in, on its Settings page: add and remove them, new recovery codes, and
 * refusing the approval page (direct-only). Each change is signed with the password.
 */
@Composable
fun SigninKeysSection(account: String) {
    val model = LocalContext.current.model
    var keys by remember { mutableStateOf<SigninKeysData?>(null) }
    var failed by remember { mutableStateOf<String?>(null) }
    var adding by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<SigninKeyData?>(null) }
    var newCodes by remember { mutableStateOf(false) }
    var directOnly by remember { mutableStateOf<Boolean?>(null) }
    var codes by remember { mutableStateOf<List<String>?>(null) }
    suspend fun load() {
        runCatching { model.call { it.signinKeys(account) } }.onSuccess { keys = it; failed = null }.onFailure { failed = errorText(it) }
    }
    LaunchedEffect(account) { load() }
    Text("Security keys for signing in", color = P.muted, style = MaterialTheme.typography.labelLarge)
    Group {
        val k = keys
        when {
            k != null -> {
                k.keys.forEach { s ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(s.name, color = P.fg)
                            Text("Added ${dayText(s.added.toLong())}", color = P.muted, style = MaterialTheme.typography.bodySmall)
                        }
                        TextButton(onClick = { removing = s }) { Text("Remove", color = P.danger) }
                    }
                }
                NavRow("Add a security key", "A YubiKey or another FIDO2 key, over NFC or USB", icon = Icons.Rounded.Key) { adding = true }
            }
            failed != null -> Text(failed!!, color = P.muted, modifier = Modifier.padding(12.dp))
            else -> Loading()
        }
    }
    keys?.let { k ->
        val text = if (k.keys.isEmpty()) "Signing in on a new device needs only your password and Secret Key. With a security key added, it needs the key too."
        else "Signing in on a new device needs one of these keys, besides your password and Secret Key. ${k.codesLeft} recovery ${if (k.codesLeft == 1u) "code" else "codes"} left: each one signs in once in place of a key."
        Text(text, color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 12.dp))
        if (k.keys.isNotEmpty()) {
            Group {
                NavRow("New recovery codes", "The ones you have now stop working") { newCodes = true }
                SwitchRow("Refuse sign-ins approved on the server's page", k.directOnly) { directOnly = it }
            }
            Text(
                "Then only a key asked by the device signing in (the Plaintext CLI, the browser extension, or the web app at your server's own address), or a recovery code, finishes a sign-in, so nobody can trick you into approving theirs. This app can then sign in only with a recovery code. Turning it on signs out the devices your key didn't let in.",
                color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 12.dp),
            )
        }
    }
    if (adding) AddSigninKeyDialog(account, keys?.keys.orEmpty(), onDismiss = { adding = false }) { new ->
        adding = false
        if (new.isNotEmpty()) codes = new
        model.flash("Security key added")
        model.scope.launch { load() }
    }
    removing?.let { key ->
        val last = if (keys?.keys?.size == 1) "It's the last one, so signing in won't need a key any more, and the recovery codes stop working." else "Signing in won't take this key any more."
        SigninKeysChange(account, "Remove ${key.name}?", last, "Remove", danger = true, onDismiss = { removing = null }, change = { core, sk, pw -> core.removeSigninKey(account, sk, pw, key.id) }) {
            removing = null
            model.flash("Removed ${key.name}")
            model.scope.launch { load() }
        }
    }
    if (newCodes) SigninKeysChange(
        account, "New recovery codes?", "The recovery codes you have now stop working, and the new ones show once.", "Make new codes",
        ifLocked = LOST_CODES,
        onDismiss = { newCodes = false }, change = { core, sk, pw -> core.newRecoveryCodes(account, sk, pw) },
    ) { new ->
        newCodes = false
        codes = new
        model.scope.launch { load() }
    }
    directOnly?.let { on ->
        val (title, text) = if (on) "Refuse the approval page?" to "Sign-ins approved on the server's page stop working, and the devices your key didn't let in are signed out. Signing in on this phone then takes a recovery code."
        else "Allow the approval page again?" to "Sign-ins can then be approved on the server's page with your key again."
        SigninKeysChange(account, title, text, if (on) "Refuse" else "Allow", onDismiss = { directOnly = null }, change = { core, sk, pw -> core.setSigninDirectOnly(account, sk, pw, on) }) {
            directOnly = null
            model.flash(if (on) "The approval page is refused now" else "The approval page works again")
            model.scope.launch { load() }
        }
    }
    codes?.let { RecoveryCodesDialog(it) { codes = null } }
}

@Composable
private fun AddSigninKeyDialog(account: String, have: List<SigninKeyData>, onDismiss: () -> Unit, onAdded: (List<String>) -> Unit) {
    val context = LocalContext.current
    val model = context.model
    val sk = remember(account) { model.vault.secretKey(account) }
    var name by remember { mutableStateOf(if (have.isEmpty()) "YubiKey" else "YubiKey ${have.size + 1}") }
    var password by remember { mutableStateOf("") }
    var pin by remember { mutableStateOf("") }
    var waiting by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var step by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableStateOf(0) } // a new attempt finds a key that's still plugged in
    // The credential the key made (with its RP ID), kept for another tap when proving it didn't get through.
    var made by remember { mutableStateOf<Pair<String, ByteArray>?>(null) }
    var secondTap by remember { mutableStateOf(false) }
    if (waiting) DisposableEffect(attempt) {
        val activity = context as Activity
        val yk = YubiKitManager(context)
        val inUse = AtomicBoolean(false)
        val use = { device: YubiKeyDevice ->
            if (inUse.compareAndSet(false, true)) model.scope.launch {
                busy = true
                error = null
                val epoch = model.epoch
                try {
                    val codes = withContext(Dispatchers.IO) {
                        Ctap(device).use { key ->
                            // Two touches: one makes the login, the other proves it (a fingerprint on a YubiKey Bio).
                            // Over NFC a tap counts as one touch (the key answers a second with 0x34 until it's
                            // powered up again), so the proof takes a second tap.
                            val (rp, reg) = made ?: model.core.signinKeyRequest(account).let { r ->
                                step = "Touch the key now (1 of 2)."
                                r.rpId to key.register(r, have.map { it.id }, pin)
                            }.also { made = it; if (device is NfcYubiKeyDevice) return@withContext null }
                            val proof = model.core.signinKeyProof(account, reg)
                            step = "Touch the key once more (2 of 2)."
                            val (authData, signature) = key.prove(rp, proof, pin)
                            step = "Saving…"
                            model.core.addSigninKey(account, sk!!, password, name.trim(), proof, SigninKeyAnswer(authData, signature))
                        }
                    }
                    if (codes == null) secondTap = true
                    // A lock meanwhile threw this screen away: the first key's codes can't show here any more.
                    else if (model.epoch != epoch) { if (codes.isNotEmpty()) model.warn("Plaintext locked before it could show the recovery codes for your new key. Make new ones under Settings → your account.") }
                    else onAdded(codes)
                } catch (e: Throwable) {
                    Log.w("Plaintext", "adding a security key", e)
                    val (found, retry) = keyError(e)
                    // No answer to saving the first key: it may be added, with codes this never got.
                    val text = if (e is PlaintextException.Network && step == "Saving…" && have.isEmpty()) "$found If the key shows in the list, make new recovery codes for it." else found
                    // The key's own code and the step it refused at, for a report.
                    val code = (e as? CtapException ?: e.cause as? CtapException)?.ctapError
                    error = if (code == null) text else "$text [CTAP 0x%02x at: %s]".format(code, step ?: "the start")
                    // The proof refused until the key is powered up again: take it away (or unplug it), then once more.
                    if (code == CtapException.ERR_PIN_AUTH_BLOCKED && made != null) { error = null; secondTap = true }
                    // Back to the form for a wrong password, PIN or name; the server's refusal spent the proof too.
                    else if (!retry) { waiting = false; made = null; secondTap = false }
                } finally {
                    busy = false
                    step = null
                    inUse.set(false)
                }
            }
        }
        // The USB permission prompt mustn't lock the app ("Lock immediately").
        model.external = true
        runCatching { yk.startNfcDiscovery(NfcConfiguration(), activity) { use(it) } } // no NFC: USB only
        yk.startUsbDiscovery(UsbConfiguration().setDeviceFilter(DeviceFilter())) { use(it) } // any FIDO2 key, not only Yubico's
        onDispose {
            runCatching { yk.stopNfcDiscovery(activity) }
            yk.stopUsbDiscovery()
            model.external = false
        }
    }
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Add a security key") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (!waiting) {
                    Field("Name", name, { name = it })
                    Field("Password", password, { password = it }, kind = Input.Password,
                        note = "Your current Plaintext password, the one you unlock with. It signs this change, so nobody holding your unlocked phone can add a key of their own.")
                    Field("Key PIN", pin, { pin = it }, kind = Input.Password,
                        note = "The key's own FIDO2 PIN, not your password: the key asks for it before it makes a login. Leave it empty if your key has none.")
                    Text(
                        if (have.isEmpty()) "Once it's added, signing in on a new device needs this key too, besides your password and Secret Key. You'll get recovery codes for when you don't have it."
                        else "Any one of your keys will sign in, so a spare kept somewhere safe covers a lost one. Your recovery codes stay the same.",
                        color = P.muted, style = MaterialTheme.typography.bodySmall,
                    )
                    if (sk == null) ErrorNote("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.")
                } else Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (busy) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp) else Icon(Icons.Rounded.Nfc, null, tint = P.muted)
                    Text(if (busy) step ?: "Keep holding the key…" else if (secondTap) "One more: take the key away (or unplug it), then hold it to the phone again, or plug it back in and touch it (2 of 2)." else "Hold the key to the back of the phone, or plug it in and touch it when it blinks.")
                }
                ErrorNote(error)
            }
        },
        confirmButton = {
            if (!waiting) TextButton(enabled = sk != null && name.isNotBlank() && password.isNotEmpty(), onClick = { error = null; waiting = true }) { Text("Continue") }
            else if (!busy && error != null) TextButton(onClick = { error = null; attempt++ }) { Text("Try again") }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Cancel") } },
    )
}

/** A change to the sign-in keys, signed with the password: [change] runs it with the Secret Key and the password. */
@Composable
private fun <T> SigninKeysChange(
    account: String, title: String, text: String, confirm: String, danger: Boolean = false, onDismiss: () -> Unit,
    /**
     * For a result shown only here (new recovery codes): said when a lock cut the screen off after the change went
     * through, and added to an error after which the server may have made the change anyway.
     */
    ifLocked: String? = null,
    change: (PlaintextApp, sk: String, password: String) -> T, onDone: (T) -> Unit,
) {
    val model = LocalContext.current.model
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(text)
                Field("Password", password, { password = it }, kind = Input.Password)
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && password.isNotEmpty(), onClick = {
                val sk = model.vault.secretKey(account) ?: run { error = "This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."; return@TextButton }
                busy = true
                val pw = password
                // Any lock meanwhile, even one already unlocked again, threw this dialog's screen away.
                val epoch = model.epoch
                model.act {
                    try {
                        val r = model.call { change(it, sk, pw) }
                        if (model.epoch != epoch) ifLocked?.let(model::warn) else onDone(r)
                    } catch (e: Exception) {
                        // A lock mid-call: the server may have made the change, and this dialog is gone.
                        if (model.epoch != epoch && ifLocked != null) model.warn(ifLocked)
                        // No answer: the server may have made the change all the same.
                        // ponytail: a proxy's 5xx after the server's commit isn't caught; the flat error carries no status.
                        else if (ifLocked != null && e is PlaintextException.Network)
                            error = errorText(e) + " Your old recovery codes may no longer work, so make new ones again."
                        else error = errorText(e)
                    } finally { busy = false }
                }
            }) { if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else if (danger) Text(confirm, color = P.danger) else Text(confirm) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Cancel") } },
    )
}

private const val LOST_CODES = "Plaintext locked before it could show your new recovery codes, so the old ones may no longer work. Make new ones again under Settings → your account."

/** Shown once, after adding the first key or making new ones. */
@Composable
private fun RecoveryCodesDialog(codes: List<String>, onDone: () -> Unit) {
    val model = LocalContext.current.model
    AlertDialog(
        onDismissRequest = {}, // only Done: they're never shown again
        title = { Text("Recovery codes") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Each one signs in once in place of your key. Write them down now and keep them apart from your keys: they won't be shown again.")
                codes.forEach { Text(it, fontFamily = FontFamily.Monospace, color = P.fg) }
            }
        },
        confirmButton = { TextButton(onClick = onDone) { Text("Done") } },
        dismissButton = { TextButton(onClick = { model.copy(codes.joinToString("\n"), "Recovery codes") }) { Text("Copy") } },
    )
}
