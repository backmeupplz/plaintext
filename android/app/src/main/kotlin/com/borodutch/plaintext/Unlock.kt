package com.borodutch.plaintext

import android.app.KeyguardManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.rounded.Face
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenu
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.launch
import uniffi.plaintext_ffi.PlaintextException

/**
 * One prompt; on success the stored sessions open (the Keystore key allows a few seconds). [allow]: a strong biometric, the
 * screen lock ([Vault.unlockWith]) or both. With the screen lock, Android shows no [negative] button: closing the
 * prompt counts as it.
 */
fun promptBiometrics(
    activity: FragmentActivity,
    title: String,
    subtitle: String? = null,
    allow: Int = BIOMETRIC_STRONG,
    negative: String = t("Use password"),
    onNegative: () -> Unit = {},
    onSuccess: () -> Unit,
) {
    val credential = allow and DEVICE_CREDENTIAL != 0
    val prompt = BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = onSuccess()
        override fun onAuthenticationError(code: Int, message: CharSequence) {
            if (code == BiometricPrompt.ERROR_NEGATIVE_BUTTON || (credential && code == BiometricPrompt.ERROR_USER_CANCELED)) onNegative()
        }
    })
    prompt.authenticate(
        BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .apply { if (subtitle != null) setSubtitle(subtitle) }
            .setAllowedAuthenticators(allow)
            .apply { if (!credential) setNegativeButtonText(negative) }
            .build(),
    )
}

/** The phone's owner: fingerprint, face or the screen lock PIN. No key is opened, so a weak biometric is enough. */
fun confirmOwner(activity: FragmentActivity, title: String, onSuccess: () -> Unit) {
    BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = onSuccess()
    }).authenticate(BiometricPrompt.PromptInfo.Builder().setTitle(title).setAllowedAuthenticators(BIOMETRIC_WEAK or DEVICE_CREDENTIAL).build())
}

/** Biometrics right away; a password below as the fallback. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun UnlockScreen(feedback: Boolean = true) {
    val context = LocalContext.current
    val activity = context as FragmentActivity
    val model = context.model
    val scope = rememberCoroutineScope()
    var password by remember { mutableStateOf("") }
    var accountId by remember { mutableStateOf(model.lockedAccounts.firstOrNull()?.id ?: "") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var signingIn by rememberSaveable { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    // This screen's unlock is waiting for the account's security key.
    var keyStep by rememberSaveable { mutableStateOf(false) }
    // Bumped each time the app comes to the front: the biometric name is read again (a face removed meanwhile, say).
    var starts by remember { mutableIntStateOf(0) }
    val target = model.known(accountId) ?: model.lockedAccounts.firstOrNull()
    // A function: the observer below asks again each time, since biometrics may have been turned off or the sessions dropped since.
    fun canBiometric() = model.vault.unlockWith != 0 && model.vault.anySession()

    fun biometric() = promptBiometrics(activity, t("Unlock your vaults"), allow = model.vault.unlockWith) { model.unlockWithStoredSessions() }
    fun unlock() {
        val k = target ?: return
        if (password.isEmpty() || busy) return
        busy = true
        error = null
        val pw = password
        scope.launch {
            try {
                model.unlock(k, pw)
                password = ""
            } catch (_: PlaintextException.KeyNeeded) {
                keyStep = true
                password = ""
            } catch (e: Exception) {
                error = errorText(e)
            } finally {
                busy = false
            }
        }
    }
    // Prompt whenever the app comes to the front locked (also right after the phone itself is unlocked).
    val owner = androidx.compose.ui.platform.LocalLifecycleOwner.current
    androidx.compose.runtime.DisposableEffect(owner) {
        val o = androidx.lifecycle.LifecycleEventObserver { _, e ->
            if (e == androidx.lifecycle.Lifecycle.Event.ON_START) starts++
            if (e == androidx.lifecycle.Lifecycle.Event.ON_START && canBiometric() && !model.unlocking && !signingIn) biometric()
        }
        owner.lifecycle.addObserver(o)
        onDispose { owner.lifecycle.removeObserver(o) }
    }

    // A lock ends what the owner's check allowed, and closes the sign-in.
    LaunchedEffect(model.ownerChecked) { if (!model.ownerChecked) signingIn = false }
    if (signingIn) {
        Onboarding(adding = true, signIn = true, onClose = { signingIn = false; model.endOwnerCheck() })
        return
    }

    Column(
        Modifier.fillMaxSize().unobscured().statusBarsPadding().navigationBarsPadding().imePadding().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(24.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Wordmark(36.sp)
        // Which account this opens; with several, the picker below names each.
        if (model.known.size == 1) target?.let {
            Text(t("{name} on {server}", "name" to it.username, "server" to it.host), color = P.muted, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        }
        // Reading starts here recomposes on each start, so the button follows what the observer above checks.
        if (starts >= 0 && canBiometric()) {
            // Not the default pill, whose round ends cut a long label.
            TextButton(onClick = ::biometric, enabled = !model.unlocking, shape = MaterialTheme.shapes.large) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    val name = remember(starts) { Vault.biometricName(context) }
                    val screenLock = model.vault.unlockWith == DEVICE_CREDENTIAL
                    val icon = if (screenLock) Icons.Rounded.Lock else if (Vault.biometricKind(context) == "face") Icons.Rounded.Face else Icons.Rounded.Fingerprint
                    if (model.unlocking) CircularProgressIndicator(Modifier.size(52.dp)) else Icon(icon, null, Modifier.size(56.dp), tint = P.accent)
                    Text(if (screenLock) t("Unlock with your screen lock") else t("Unlock with your {name}", "name" to name), color = P.accent, style = MaterialTheme.typography.titleMedium)
                }
            }
        }
        Column(Modifier.widthIn(max = 380.dp).fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (model.known.size > 1) {
                ExposedDropdownMenuBox(expanded = menu, onExpandedChange = { menu = it }) {
                    OutlinedTextField(
                        value = target?.name ?: "", onValueChange = {}, readOnly = true, label = { Text(t("Account")) },
                        modifier = Modifier.fillMaxWidth().menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
                    )
                    ExposedDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        model.lockedAccounts.forEach { k ->
                            DropdownMenuItem(text = { Text(k.name) }, onClick = { accountId = k.id; menu = false })
                        }
                    }
                }
            }
            if (keyStep && model.keyPage != null) KeyStep { model.finishUnlock(it) }
            else Field(
                if (model.known.size > 1) t("Password for {name}", "name" to (target?.username ?: "")) else t("Password"), password, { password = it },
                kind = Input.Password, onDone = ::unlock,
                trailing = {
                    if (busy) CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
                    else IconButton(onClick = ::unlock, enabled = password.isNotEmpty()) { Icon(Icons.AutoMirrored.Rounded.ArrowForward, t("Unlock"), tint = P.accent) }
                },
            )
            ErrorNote(error)
        }
        Spacer(Modifier.weight(1f))
        // Only after the owner's fingerprint, face or PIN: otherwise anyone holding the phone could add an account and reach Settings.
        // Not on a phone without a screen lock: signing out of every account there brings back first run.
        if (context.getSystemService(KeyguardManager::class.java).isDeviceSecure) TextButton(onClick = {
            confirmOwner(activity, t("Confirm it's you to add an account")) { if (model.ownerConfirmed()) { model.cancelKeyStep(); signingIn = true } }
        }) { Text(t("Sign in with your Emergency Kit"), color = P.muted) }
        if (feedback) FeedbackLink()
    }
}
