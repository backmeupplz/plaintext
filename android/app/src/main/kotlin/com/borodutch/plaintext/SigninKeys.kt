package com.borodutch.plaintext

import android.app.Activity
import android.content.Intent
import android.net.Uri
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
import androidx.compose.material3.LocalTextStyle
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
import androidx.compose.ui.text.style.TextDirection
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
import uniffi.plaintext_ffi.LoginResult
import uniffi.plaintext_ffi.PendingKeyRequest
import uniffi.plaintext_ffi.PlaintextApp
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.SigninKeyAnswer
import uniffi.plaintext_ffi.SigninKeyData
import uniffi.plaintext_ffi.SigninKeyProof
import uniffi.plaintext_ffi.SigninKeyRequest
import uniffi.plaintext_ffi.SigninKeysData

/*
 * Security keys for signing in (DESIGN "Signing in with a security key"), added and asked from the phone itself. The
 * app asks the key over NFC or USB (CTAP, through Yubico's yubikit, which needs no Play Services) and names the
 * server's host as the RP ID, as the CLI does; Rust builds the clientDataJSON a browser there would. The server's
 * approval page stays as a fallback when signing in.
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

    /** The new credential's answer to `p` (a touch): authenticatorData and signature. */
    fun prove(rpId: String, p: SigninKeyProof, pin: String): Pair<ByteArray, ByteArray> {
        val a = get(rpId, listOf(p.credentialId), p.clientDataHash, pin)
        return a.authenticatorData to a.signature
    }

    /** An answer to a waiting sign-in from whichever of `r`'s credentials the key holds (a touch): that credential,
     *  authenticatorData and signature. */
    fun signIn(r: PendingKeyRequest, pin: String): Triple<ByteArray, ByteArray, ByteArray> {
        val a = get(r.rpId, r.credentialIds, r.clientDataHash, pin)
        // A key may leave the credential out when there was only one to choose from.
        val id = (a.credential?.get("id") as? ByteArray) ?: r.credentialIds.singleOrNull()
            ?: throw UserError(t("The key didn't say which of its logins answered. Try again."))
        return Triple(id, a.authenticatorData, a.signature)
    }

    /** No PIN, unless the key wants it for every use (alwaysUv), as signing in on the CLI does. */
    private fun get(rpId: String, ids: List<ByteArray>, hash: ByteArray, pin: String): Ctap2Session.AssertionData {
        val o = PublicKeyCredentialRequestOptions(hash, null, rpId, ids.map { PublicKeyCredentialDescriptor("public-key", it) }, UserVerificationRequirement.DISCOURAGED, null)
        return try {
            client.get(hash, o, rpId, null)
        } catch (e: ClientError) {
            if (!needsPin(e) || pin.isEmpty()) throw e
            client.get(hash, o, rpId, pin.toCharArray())
        }
    }
}

private fun needsPin(e: Throwable) = e is PinRequiredClientError || (e.cause as? CtapException)?.ctapError == CtapException.ERR_PUAT_REQUIRED

/** What went wrong with the key, worded for people; `retry`: holding it to the phone again may work. */
private fun keyError(e: Throwable): Pair<String, Boolean> = when (e) {
    is UserError, is PlaintextException -> errorText(e) to false
    is PinRequiredClientError -> t("This key has a PIN. Type it, then try again.") to false
    is ClientError -> (e.cause as? CtapException)?.let { keyError(it) } ?: (t("Couldn't use this key ({error}). Try again.", "error" to "${e.errorCode}: ${e.message ?: e.cause?.message}") to true)
    is CtapException -> when (e.ctapError) {
        CtapException.ERR_PIN_INVALID -> t("That PIN is wrong. Check it, then try again.") to false
        CtapException.ERR_PIN_AUTH_BLOCKED -> t("Too many wrong PINs in a row. Take the key away or unplug it, then try again.") to false
        CtapException.ERR_PIN_BLOCKED -> t("This key's PIN is blocked after too many wrong tries. Resetting its FIDO2 app (with Yubico Authenticator, say) unblocks it, but erases its other FIDO2 logins.") to false
        CtapException.ERR_PUAT_REQUIRED -> t("This key needs its PIN. Type it, then try again.") to false
        CtapException.ERR_CREDENTIAL_EXCLUDED -> t("This key is already added to this account.") to false
        CtapException.ERR_NO_CREDENTIALS -> t("This key isn't one this account signs in with. Try another key.") to true
        CtapException.ERR_USER_ACTION_TIMEOUT, CtapException.ERR_ACTION_TIMEOUT -> t("The key wasn't touched in time. Try again.") to true
        CtapException.ERR_OPERATION_DENIED -> t("The key declined. Try again.") to true
        else -> t("The key refused ({error}). Try again.", "error" to (e.message ?: e.javaClass.simpleName)) to true
    }
    is IOException -> t("The key was taken away too soon. Hold it to the phone until this says it's done, or plug it in again.") to true
    else -> t("Couldn't use this key: {error}", "error" to (e.message ?: e.javaClass.simpleName)) to true
}

/**
 * A sign-in waiting for the account's security key: the phone asks the key itself right away, held to it or plugged in
 * (a touch, and its PIN only if it wants it for every use), as the CLI does; [finish] runs how it finishes. Or the
 * server's page in the browser asks it, then Continue finishes here, unless the account refuses the page. Or a
 * recovery code.
 */
@Composable
fun KeyStep(finish: suspend (how: (PlaintextApp) -> LoginResult) -> Unit) {
    val context = LocalContext.current
    val model = context.model
    var code by remember { mutableStateOf("") }
    var pin by remember { mutableStateOf("") }
    var wantsPin by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var touching by remember { mutableStateOf(false) }
    // The account refuses the approval page: only the key or a recovery code finishes the sign-in here.
    val direct = remember(model.keyPage) { model.core.pendingDirectOnly() }
    // None of the account's keys was added for this address: the key can't answer here, so it isn't asked.
    val request = remember(model.keyPage) { runCatching { model.core.pendingKeyRequest() } }
    var error by remember(request) { mutableStateOf(request.exceptionOrNull()?.let { errorText(it) }) }
    var attempt by remember { mutableStateOf(0) } // a new attempt finds a key that's still plugged in
    val req = request.getOrNull()
    if (req != null) DisposableEffect(attempt) {
        val activity = context as Activity
        val yk = YubiKitManager(context)
        val inUse = AtomicBoolean(false)
        val use = { device: YubiKeyDevice ->
            if (!busy && inUse.compareAndSet(false, true)) model.scope.launch {
                touching = true
                error = null
                val page = model.keyPage
                try {
                    val (id, authData, signature) = withContext(Dispatchers.IO) { Ctap(device).use { it.signIn(req, pin) } }
                    // Cancelled or locked meanwhile, or another sign-in waits now: this one is gone.
                    if (page == null || model.keyPage != page) return@launch
                    busy = true // Cancel waits for the server's answer, as after Continue
                    try { finish { it.finishLoginWithKey(id, authData, signature, null) } } finally { busy = false }
                    if (model.keyPage == page) model.keyPage = null
                } catch (e: Throwable) {
                    Log.w("Plaintext", "signing in with a security key", e)
                    error = when {
                        needsPin(e) -> { wantsPin = true; t("This key wants its PIN. Type it, then hold the key to the phone again, or tap Use my security key and touch it.") }
                        e is ClientError && e.errorCode == ClientError.Code.DEVICE_INELIGIBLE -> t("This key isn't one this account signs in with. Try another key.")
                        else -> keyError(e).first
                    }
                } finally {
                    touching = false
                    inUse.set(false)
                }
            }
        }
        // Not `model.external`, unlike adding a key: this step can stay on screen for long, and "Lock immediately" (and
        // Autofill) mustn't wait on it. The USB permission prompt is translucent, so it doesn't count as leaving.
        runCatching { yk.startNfcDiscovery(NfcConfiguration(), activity) { use(it) } } // no NFC: USB only
        yk.startUsbDiscovery(UsbConfiguration().setDeviceFilter(DeviceFilter())) { use(it) } // any FIDO2 key, not only Yubico's
        onDispose {
            runCatching { yk.stopNfcDiscovery(activity) }
            yk.stopUsbDiscovery()
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(t("This account needs your security key to sign in on this device."), style = MaterialTheme.typography.titleMedium)
        if (req != null) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                if (touching) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp) else Icon(Icons.Rounded.Nfc, null, tint = P.muted)
                Text(if (touching) t("Keep holding the key…") else t("Hold your key to the back of the phone, or plug it in and touch it when it blinks."))
            }
            if (wantsPin) Field(t("Key PIN"), pin, { pin = it }, kind = Input.Password,
                note = t("The key's own FIDO2 PIN, not your password."), onDone = { if (!touching && !busy) { error = null; attempt++ } })
            // Listens again: finds a key that's still plugged in, after a wrong one or a PIN.
            PrimaryButton(t("Use my security key"), { error = null; attempt++ }, enabled = !touching && !busy)
        }
        ErrorNote(error)
        if (direct) Text(
            t("This account refuses sign-ins approved on your server's page, so only your key or one of your recovery codes signs in here."),
            color = P.muted, style = MaterialTheme.typography.bodySmall,
        ) else {
            SecondaryButton(t("Approve on my server’s page instead"), {
                val page = model.keyPage ?: return@SecondaryButton
                model.external = true
                runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(page))) }
                    .onFailure { model.external = false; error = t("No app on this phone can open the approval page. Install a web browser, then try again.") }
            })
            Text(
                t("That opens a page on your server in the browser, which asks your key. Then come back here and continue. Only approve a sign-in you just started yourself. Because that page could be sent to you by someone else, this phone will ask for the key again at its next sign-in."),
                color = P.muted, style = MaterialTheme.typography.bodySmall,
            )
        }
        Field(if (direct) t("Recovery code") else t("Or a recovery code"), code, { code = it }, kind = Input.Secret, revealed = true)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            TextButton(onClick = { model.cancelKeyStep() }, enabled = !busy) { Text(t("Cancel")) }
            if (busy) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
            else TextButton(onClick = {
                busy = true
                error = null
                val c = code.trim().ifEmpty { null }
                val page = model.keyPage
                // The model's scope, not this screen's: a lock meanwhile takes the screen away, and the finish must
                // still reach [Model.finishUnlock]'s guard, which closes what it opened.
                model.scope.launch {
                    try {
                        finish { it.finishLogin(c) }
                        // Not another sign-in's that waits by now.
                        if (model.keyPage == page) model.keyPage = null
                    } catch (e: Exception) {
                        error = errorText(e)
                    } finally {
                        busy = false
                    }
                }
            }, enabled = !touching && (!direct || code.isNotBlank())) { Text(t("Continue")) }
        }
    }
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
    Text(t("Security keys for signing in"), color = P.muted, style = MaterialTheme.typography.labelLarge)
    Group {
        val k = keys
        when {
            k != null -> {
                k.keys.forEach { s ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(s.name, color = P.fg)
                            Text(t("Added {date}", "date" to dayText(s.added.toLong())), color = P.muted, style = MaterialTheme.typography.bodySmall)
                        }
                        TextButton(onClick = { removing = s }) { Text(t("Remove"), color = P.danger) }
                    }
                }
                NavRow(t("Add a security key"), t("A YubiKey or another FIDO2 key, over NFC or USB"), icon = Icons.Rounded.Key) { adding = true }
            }
            failed != null -> Text(failed!!, color = P.muted, modifier = Modifier.padding(12.dp))
            else -> Loading()
        }
    }
    keys?.let { k ->
        val text = if (k.keys.isEmpty()) t("Signing in on a new device needs only your password and Secret Key. With a security key added, it needs the key too.")
        else t("Signing in on a new device needs one of these keys, besides your password and Secret Key. {n} recovery codes left: each one signs in once in place of a key.", "n" to k.codesLeft.toInt())
        Text(text, color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 12.dp))
        if (k.keys.isNotEmpty()) {
            Group {
                NavRow(t("New recovery codes"), t("The ones you have now stop working")) { newCodes = true }
                SwitchRow(t("Refuse sign-ins approved on the server’s page"), k.directOnly) { directOnly = it }
            }
            Text(
                t("Then only a key asked by the device signing in (the Plaintext CLI, the browser extension, the Plaintext apps, or the web app at your server's own address), or a recovery code, finishes a sign-in, so nobody can trick you into approving theirs. An iPad then needs a recovery code to sign in, except on Plaintext Cloud. Turning it on signs out the devices your key didn't let in."),
                color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 12.dp),
            )
        }
    }
    if (adding) AddSigninKeyDialog(account, keys?.keys.orEmpty(), onDismiss = { adding = false }) { new ->
        adding = false
        if (new.isNotEmpty()) codes = new
        model.flash(t("Security key added"))
        model.scope.launch { load() }
    }
    removing?.let { key ->
        val last = if (keys?.keys?.size == 1) t("It’s the last one, so signing in won’t need a key any more, and the recovery codes stop working.") else t("Signing in won't take this key any more.")
        SigninKeysChange(account, t("Remove {name}?", "name" to key.name), last, t("Remove"), danger = true, onDismiss = { removing = null }, change = { core, sk, pw -> core.removeSigninKey(account, sk, pw, key.id) }) {
            removing = null
            model.flash(t("Removed {name}", "name" to key.name))
            model.scope.launch { load() }
        }
    }
    if (newCodes) SigninKeysChange(
        account, t("New recovery codes?"), t("The recovery codes you have now stop working, and the new ones show once."), t("Make new codes"),
        ifLocked = LOST_CODES,
        onDismiss = { newCodes = false }, change = { core, sk, pw -> core.newRecoveryCodes(account, sk, pw) },
    ) { new ->
        newCodes = false
        codes = new
        model.scope.launch { load() }
    }
    directOnly?.let { on ->
        val (title, text) = if (on) t("Refuse the approval page?") to t("Sign-ins approved on the server's page stop working, and the devices your key didn't let in are signed out. Signing in on a phone then takes your key held to it, or a recovery code.")
        else t("Allow the approval page again?") to t("Sign-ins can then be approved on the server's page with your key again.")
        SigninKeysChange(account, title, text, if (on) t("Refuse") else t("Allow"), onDismiss = { directOnly = null }, change = { core, sk, pw -> core.setSigninDirectOnly(account, sk, pw, on) }) {
            directOnly = null
            model.flash(if (on) t("The approval page is refused now") else t("The approval page works again"))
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
                                step = /* i18n */ "Touch the key now (1 of 2)."
                                r.rpId to key.register(r, have.map { it.id }, pin)
                            }.also { made = it; if (device is NfcYubiKeyDevice) return@withContext null }
                            val proof = model.core.signinKeyProof(account, reg)
                            step = /* i18n */ "Touch the key once more (2 of 2)."
                            val (authData, signature) = key.prove(rp, proof, pin)
                            step = /* i18n */ "Saving…"
                            model.core.addSigninKey(account, sk!!, password, name.trim(), proof, SigninKeyAnswer(authData, signature))
                        }
                    }
                    if (codes == null) secondTap = true
                    // A lock meanwhile threw this screen away: the first key's codes can't show here any more.
                    else if (model.epoch != epoch) { if (codes.isNotEmpty()) model.warn(t("Plaintext locked before it could show the recovery codes for your new key. Make new ones under Settings → your account.")) }
                    else onAdded(codes)
                } catch (e: Throwable) {
                    Log.w("Plaintext", "adding a security key", e)
                    val (found, retry) = keyError(e)
                    // No answer to saving the first key: it may be added, with codes this never got.
                    val text = if (e is PlaintextException.Network && step == "Saving…" && have.isEmpty()) found + " " + t("If the key shows in the list, make new recovery codes for it.") else found
                    // The key's own code and the step it refused at, for a report.
                    val code = (e as? CtapException ?: e.cause as? CtapException)?.ctapError
                    // Appended, not formatted: a translated text may hold a %.
                    error = if (code == null) text else text + " [CTAP 0x%02x at: %s]".format(code, step ?: "the start")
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
    HoldLinks(busy)
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(t("Add a security key")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (!waiting) {
                    Field(t("Name"), name, { name = it })
                    Field(t("Password"), password, { password = it }, kind = Input.Password,
                        note = t("Your current Plaintext password, the one you unlock with. It signs this change, so nobody holding your unlocked phone can add a key of their own."))
                    Field(t("Key PIN"), pin, { pin = it }, kind = Input.Password,
                        note = t("The key's own FIDO2 PIN, not your password: the key asks for it before it makes a login. Leave it empty if your key has none."))
                    Text(
                        if (have.isEmpty()) t("Once it's added, signing in on a new device needs this key too, besides your password and Secret Key. You'll get recovery codes for when you don't have it.")
                        else t("Any one of your keys will sign in, so a spare kept somewhere safe covers a lost one. Your recovery codes stay the same."),
                        color = P.muted, style = MaterialTheme.typography.bodySmall,
                    )
                    if (sk == null) ErrorNote(t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."))
                } else Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (busy) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp) else Icon(Icons.Rounded.Nfc, null, tint = P.muted)
                    Text(if (busy) step?.let { t(it) } ?: t("Keep holding the key…") else if (secondTap) t("One more: take the key away (or unplug it), then hold it to the phone again, or plug it back in and touch it (2 of 2).") else t("Hold the key to the back of the phone, or plug it in and touch it when it blinks."))
                }
                ErrorNote(error)
            }
        },
        confirmButton = {
            if (!waiting) TextButton(enabled = sk != null && name.isNotBlank() && password.isNotEmpty(), onClick = { error = null; waiting = true }) { Text(t("Continue")) }
            else if (!busy && error != null) TextButton(onClick = { error = null; attempt++ }) { Text(t("Try again")) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(t("Cancel")) } },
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
    HoldLinks(busy)
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(text)
                Field(t("Password"), password, { password = it }, kind = Input.Password)
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && password.isNotEmpty(), onClick = {
                val sk = model.vault.secretKey(account) ?: run { error = t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."); return@TextButton }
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
                            error = errorText(e) + " " + t("Your old recovery codes may no longer work, so make new ones again.")
                        else error = errorText(e)
                    } finally { busy = false }
                }
            }) { if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else if (danger) Text(confirm, color = P.danger) else Text(confirm) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(t("Cancel")) } },
    )
}

private val LOST_CODES get() = t("Plaintext locked before it could show your new recovery codes, so the old ones may no longer work. Make new ones again under Settings → your account.")

/** Shown once, after adding the first key or making new ones. */
@Composable
private fun RecoveryCodesDialog(codes: List<String>, onDone: () -> Unit) {
    val model = LocalContext.current.model
    HoldLinks(true)
    AlertDialog(
        onDismissRequest = {}, // only Done: they're never shown again
        title = { Text(t("Recovery codes")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(t("Each one signs in once in place of your key. Write them down now and keep them apart from your keys: they won't be shown again."))
                codes.forEach { Text(it, fontFamily = FontFamily.Monospace, color = P.fg, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr)) }
            }
        },
        confirmButton = { TextButton(onClick = onDone) { Text(t("Done")) } },
        dismissButton = { TextButton(onClick = { model.copy(codes.joinToString("\n"), t("Recovery codes")) }) { Text(t("Copy")) } },
    )
}
