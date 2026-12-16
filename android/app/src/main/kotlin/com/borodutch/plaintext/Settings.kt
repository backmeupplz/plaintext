package com.borodutch.plaintext

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Password
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.Upload
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.credentials.providerevents.ProviderEventsManager
import androidx.credentials.providerevents.exception.ImportCredentialsCancellationException
import androidx.credentials.providerevents.exception.ImportCredentialsException
import androidx.credentials.providerevents.exception.ImportCredentialsNoExportOptionException
import androidx.credentials.providerevents.transfer.CredentialTypes
import androidx.credentials.providerevents.transfer.ImportCredentialsRequest
import uniffi.plaintext_ffi.ImportFormat
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.PairingAsk
import uniffi.plaintext_ffi.PlanInfo
import uniffi.plaintext_ffi.SessionData
import uniffi.plaintext_ffi.UserData
import uniffi.plaintext_ffi.defaultLinkPage
import uniffi.plaintext_ffi.isPairingCode
import uniffi.plaintext_ffi.passwordStrength
import uniffi.plaintext_ffi.serverInfo

/** A settings row: icon, title, optional detail, chevron. */
@Composable
fun NavRow(title: String, detail: String? = null, icon: ImageVector? = null, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 56.dp).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (icon != null) Icon(icon, null, tint = P.accent)
        Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
            Text(title, color = P.fg)
            if (detail != null) Text(detail, color = P.muted, style = MaterialTheme.typography.bodySmall)
        }
        Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, null, tint = P.muted)
    }
}

@Composable
fun SwitchRow(title: String, checked: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).toggleable(checked, enabled = enabled, role = Role.Switch, onValueChange = onChange).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, color = if (enabled) P.fg else P.muted, modifier = Modifier.weight(1f))
        Switch(checked, null, enabled = enabled)
    }
}

@Composable
fun ChoiceRow(title: String, value: Int, options: List<Pair<Int, String>>, enabled: Boolean = true, onChange: (Int) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(Modifier.fillMaxWidth().clickable(enabled = enabled) { open = true }.heightIn(min = 56.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(title, color = if (enabled) P.fg else P.muted, modifier = Modifier.weight(1f))
            Text(options.firstOrNull { it.first == value }?.second ?: "", color = P.muted)
        }
        DropdownMenu(open, { open = false }) { options.forEach { (v, l) -> DropdownMenuItem({ Text(l) }, { onChange(v); open = false }) } }
    }
}

@Composable
fun SettingsScreen() {
    val model = LocalContext.current.model
    Column(Modifier.fillMaxSize()) {
        TabTitle("Settings")
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Accounts", color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
            Group {
                model.known.forEach { k ->
                    val info = model.account(k.id)
                    NavRow(k.username, k.host + when { info == null -> " · Locked"; info.pending -> " · Changes waiting to sync"; else -> "" }, Icons.Rounded.Person) { model.open(Route.Account(k.id)) }
                }
                NavRow("Add account", icon = Icons.Rounded.Add) { model.open(Route.AddAccount) }
            }
            Group {
                NavRow("Security", "Auto-lock, biometrics, clipboard", Icons.Rounded.Security) { model.open(Route.Security) }
                AutofillRow()
                PasskeysRow()
                NavRow("Vaults and sharing", icon = Icons.Rounded.Group) { model.open(Route.Vaults) }
                NavRow("Agents", icon = Icons.Rounded.Memory) { model.open(Route.Agents) }
                NavRow("Import from 1Password, Bitwarden, CSV or Credential Exchange", icon = Icons.Rounded.Download) { model.open(Route.Import) }
                NavRow("Export to a Bitwarden file", icon = Icons.Rounded.Upload) { model.open(Route.Export) }
            }
            Group {
                var recent by remember { mutableStateOf(model.vault.sortRecent) }
                SwitchRow("Sort by recently changed", recent) { recent = it; model.vault.sortRecent = it; model.reload() }
            }
            Text("Share links", color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
            var page by remember { mutableStateOf(model.vault.linkPage.ifEmpty { defaultLinkPage() }) }
            if (model.restricted) {
                LabeledValue("Link page", page)
                Note(RESTRICTED, P.muted)
            } else {
                Field("Link page", page, { page = it; model.vault.linkPage = it.trim() }, kind = Input.Url, mono = true,
                    note = "The page that opens shared links. If you host your own copy, put its address here; never host it on your vault server.")
                if (page != defaultLinkPage()) TextButton(onClick = { page = defaultLinkPage(); model.vault.linkPage = "" }) { Text("Use getplaintext.org") }
            }
            Text("About", color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
            val context = LocalContext.current
            Group {
                Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("Version", color = P.fg, modifier = Modifier.weight(1f)); Text(BuildConfig.VERSION_NAME, color = P.muted)
                }
                NavRow("Send feedback…") { model.sendFeedback() }
                NavRow("Source code") { openUrl(context, "https://github.com/backmeupplz/plaintext") }
                NavRow("getplaintext.org") { openUrl(context, "https://getplaintext.org") }
            }
            Text("Plaintext uses post-quantum cryptography: vault keys are sealed with ML-KEM-768 + X25519, signatures use ML-DSA-65 + Ed25519, and HTTPS offers X25519MLKEM768. Your vaults are encrypted on your devices, and Plaintext Cloud or your own server keeps them only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server does see usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.", color = P.muted, style = MaterialTheme.typography.bodySmall)
            PrimaryButton("Lock now", { model.lock() }, icon = Icons.Rounded.Lock, modifier = Modifier.padding(vertical = 16.dp))
        }
    }
}

/** Plaintext as the system's Autofill service: tapping asks Android to pick it. */
@Composable
private fun AutofillRow() {
    val context = LocalContext.current
    val model = context.model
    val af = context.getSystemService(android.view.autofill.AutofillManager::class.java)?.takeIf { it.isAutofillSupported } ?: return
    var on by remember { mutableStateOf(af.hasEnabledAutofillServices()) }
    // Also after a trip to the system's settings, where another service may have been picked.
    LifecycleResumeEffect(af) {
        on = af.hasEnabledAutofillServices()
        onPauseOrDispose {}
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { on = af.hasEnabledAutofillServices() }
    NavRow(
        "Autofill",
        if (on) "On. In Chrome and other Chromium browsers, also turn on Settings → Autofill services → Autofill using another service" else "Fill passwords in apps and browsers",
        Icons.Rounded.Password,
    ) {
        // Asking again would return at once, with nothing on screen.
        if (on) return@NavRow model.say("Plaintext is your Autofill service. To switch to another one, look for Autofill service in the system settings.")
        model.external = true
        // Some phones' builds lack the screen.
        runCatching { pick.launch(Intent(android.provider.Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE, Uri.parse("package:${context.packageName}"))) }
            .onFailure { model.external = false; model.say("This phone doesn't let apps turn on Autofill. Look for Autofill service in the system settings.") }
    }
}

/** Plaintext as a passkey provider (Android 14 and later): tapping opens the system's list of providers. */
@Composable
private fun PasskeysRow() {
    if (Build.VERSION.SDK_INT < 34) return
    val context = LocalContext.current
    val model = context.model
    val cm = context.getSystemService(android.credentials.CredentialManager::class.java) ?: return
    val me = android.content.ComponentName(context, PlaintextCredentials::class.java)
    // Android 14's service throws (a NullPointerException inside it) when no provider was ever picked.
    fun enabled() = runCatching { cm.isEnabledCredentialProviderService(me) }.getOrDefault(false)
    var on by remember { mutableStateOf(enabled()) }
    LifecycleResumeEffect(cm) {
        on = enabled()
        onPauseOrDispose {}
    }
    NavRow("Passkeys", if (on) "On. Sign in with passkeys from Plaintext, and save new ones in it" else "Sign in with passkeys in apps and browsers", Icons.Rounded.Key) {
        if (on) return@NavRow model.say("Plaintext gives your passkeys to apps and browsers. To turn it off, look for Passwords, passkeys and accounts in the system settings.")
        model.external = true
        runCatching { context.startActivity(Intent(android.provider.Settings.ACTION_CREDENTIAL_PROVIDER, Uri.parse("package:${context.packageName}"))) }
            .onFailure { model.external = false; model.say("Look for Passwords, passkeys and accounts in the system settings, and turn on Plaintext there.") }
    }
}

@Composable
fun SecurityScreen() {
    val context = LocalContext.current
    val model = context.model
    var autoLock by remember { mutableStateOf(model.vault.autoLockMinutes) }
    var clip by remember { mutableStateOf(model.vault.clipboardSeconds) }
    var bio by remember { mutableStateOf(model.vault.biometrics && Vault.biometricsAvailable(context)) }
    val open = !model.restricted
    Screen("Security", onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!open) Note(RESTRICTED, P.muted)
            Group {
                ChoiceRow("Auto-lock", autoLock, listOf(0 to "Immediately", 1 to "After 1 minute", 5 to "After 5 minutes", 10 to "After 10 minutes", 60 to "After 1 hour", 480 to "After 8 hours"), open) {
                    autoLock = it; model.vault.autoLockMinutes = it
                }
                // Off while a change is stored: turning it on makes the biometric key, which can take seconds.
                SwitchRow("Unlock with ${Vault.biometricName(context)}", bio, enabled = open && Vault.biometricsAvailable(context) && Model.BIOMETRICS !in model.running) { on -> bio = on; model.biometricsChanged(on) }
                ChoiceRow("Clear copied secrets", clip, listOf(30 to "After 30 seconds", 90 to "After 90 seconds", 300 to "After 5 minutes"), open) {
                    clip = it; model.vault.clipboardSeconds = it
                }
            }
            Text(
                "Plaintext also locks when the screen turns off, and it never appears in screenshots, screen recordings or the recent apps view." +
                    (Vault.biometricsMissing(context)?.let { " $it" } ?: ""),
                color = P.muted, style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

@Composable
fun AccountScreen(account: String) {
    val context = LocalContext.current
    val model = context.model
    val known = model.known(account) ?: run { model.pop(); return }
    val info = model.account(account)
    val canPay = remember { linksOut(context) }
    var sessions by remember { mutableStateOf<List<SessionData>>(emptyList()) }
    var open by remember { mutableStateOf(false) }
    var invite by remember { mutableStateOf<String?>(null) }
    var changing by remember { mutableStateOf(false) }
    var confirmSignOut by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    // This screen's unlock is waiting for the account's security key.
    var keyStep by remember { mutableStateOf(false) }
    val sk = remember(account) { model.vault.secretKey(account) }
    val saveKit = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/pdf")) { uri ->
        if (uri != null && sk != null) model.scope.launch {
            runCatching { EmergencyKit.save(context, uri, sk, known.server, known.username) }
                .onSuccess { model.flash("Emergency Kit saved") }.onFailure { model.say("Couldn't save the Emergency Kit there. Try another place.") }
        }
    }
    var loaded by remember { mutableStateOf(false) }
    suspend fun load() {
        if (model.account(account) == null) return
        open = runCatching { model.call { serverInfo(known.server) }.open }.getOrDefault(false)
        sessions = runCatching { model.call { it.sessions(account) } }.getOrElse { model.show(it); emptyList() }
        loaded = true
    }
    LaunchedEffect(account, info != null) { load() }
    // Hidden only where the server has no teams; an error shows on the Team screen, with Try again.
    var teams by remember { mutableStateOf(false) }
    LaunchedEffect(account, info != null) { if (info != null) teams = runCatching { model.call { it.team(account) } != null }.getOrDefault(true) }
    Screen(known.name, onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Group {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    LabeledValue("Username", known.username)
                    LabeledValue("Server", known.server)
                    if (info != null) LabeledValue("Your fingerprint", info.fingerprint)
                    if (info?.admin == true) Text("Server admin", color = P.muted)
                }
            }
            info?.plan?.let { plan ->
                Group {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        LabeledValue("Plan", planText(plan), mono = false)
                        if (plan.lapsed) Text("This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait on this device until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses.", color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                    val play = model.play
                    if (play != null && plan.play.isNotEmpty()) {
                        val offers by produceState<List<Play.Offer>?>(null, plan.play) { value = play.offers(plan.play) }
                        offers?.forEach { o ->
                            NavRow("Subscribe for ${o.price} ${o.per}", "With Google Play") { model.act("play/buy") { play.buy(context as Activity, o, plan.buyer) } }
                        }
                        if (offers?.isEmpty() == true) Text("Google Play can't sell the plan on this device right now. Check that the Play Store is signed in and up to date, then open this screen again.", color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 12.dp))
                    }
                    val url = plan.checkout?.takeIf { it.startsWith("https://") }
                    if (url != null && canPay) NavRow("Subscribe", "Pay at ${Uri.parse(url).host}") {
                        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
                            .onFailure { model.say("No app on this phone can open the payment page. Install a web browser, then try again.") }
                    }
                    // Stripe's portal only where paying outside Google Play is allowed, like Subscribe.
                    val manage = plan.manage?.takeIf { it.startsWith("https://") && (plan.billed != "stripe" || canPay) }
                    if (manage != null) NavRow("Manage subscription", "At ${Uri.parse(manage).host}") {
                        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(manage))) }
                            .onFailure { model.say("No app on this phone can open the subscription page. Install a web browser, then try again.") }
                    }
                }
            }
            if (info == null) {
                Text("Locked", color = P.muted, style = MaterialTheme.typography.labelLarge)
                if (keyStep && model.keyPage != null) KeyStep { model.finishUnlock(it) }
                else {
                    Field("Password", password, { password = it }, kind = Input.Password)
                    PrimaryButton("Unlock", {
                        busy = true
                        val pw = password
                        model.act {
                            try {
                                model.unlock(known, pw)
                                password = ""
                            } catch (_: PlaintextException.KeyNeeded) {
                                keyStep = true
                                password = ""
                            } finally { busy = false }
                        }
                    }, enabled = password.isNotEmpty(), busy = busy)
                }
            } else {
                Group {
                    NavRow("Add a device", "Sign in another device by scanning its code, or show yours") { model.push(Route.AddDevice(account)) }
                    if (sk != null) {
                        NavRow("Save the Emergency Kit as PDF") { model.external = true; saveKit.launch("Plaintext Emergency Kit - ${known.username}.pdf") }
                        NavRow("Print the Emergency Kit") { EmergencyKit.print(context, sk, known.server, known.username) }
                        NavRow("Copy the Emergency Kit as text", "For a password manager") { model.copy(EmergencyKit.text(sk, known.server, known.username), "Emergency Kit") }
                    }
                    NavRow("Change password") { changing = true }
                    if (info.admin || open) NavRow("People", if (info.admin) "Invite and disable people" else "Invite someone") { model.push(Route.People(account)) }
                    if (teams) NavRow("Team", "Pay for your family or team") { model.push(Route.Team(account)) }
                }
                Text("Devices", color = P.muted, style = MaterialTheme.typography.labelLarge)
                Group {
                    if (!loaded) Loading()
                    sessions.forEach { s ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(s.device, color = P.fg)
                                Text(if (s.current) "This device" else "Since ${dayText(s.created.toLong())}", color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            if (!s.current) TextButton(onClick = { model.act("session/${s.id}") { model.call { it.endSession(account, s.id) }; load() } }) { Text("Sign out", color = P.danger) }
                        }
                    }
                }
                SigninKeysSection(account)
            }
            if (model.maySignOut(account)) TextButton(onClick = { confirmSignOut = true }) { Text("Sign out of this account", color = P.danger) }
            if (info != null) TextButton(onClick = {
                if (sk == null) model.say("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.") else deleting = true
            }) { Text("Delete account", color = P.danger) }
        }
    }
    if (changing) ChangePasswordDialog(known) { changing = false }
    if (deleting && sk != null) DeleteAccountDialog(known, sk, info?.plan) { deleting = false }
    if (confirmSignOut) AlertDialog(
        onDismissRequest = { confirmSignOut = false },
        title = { Text("Sign out of ${known.name}?") },
        text = { Text("This device forgets the account and its copies. You'll need your Emergency Kit to sign in again.") },
        confirmButton = {
            TextButton(onClick = {
                confirmSignOut = false
                // Locked, with a stored session: a fingerprint lets it end on the server too.
                if (info == null && model.vault.hasSession(account) && Vault.biometricsAvailable(context)) {
                    promptBiometrics(
                        context as FragmentActivity, "Sign out of ${known.name}", subtitle = "Also ends this device's session on the server",
                        negative = "Skip", onNegative = { model.pop(); model.signOut(account) },
                    ) { model.pop(); model.signOut(account, withStored = true) }
                } else {
                    model.pop()
                    model.signOut(account)
                }
            }) { Text("Sign out", color = P.danger) }
        },
        dismissButton = { TextButton(onClick = { confirmSignOut = false }) { Text("Cancel") } },
    )
}

/** Why app-wide settings can't change: only accounts added from the lock screen are open (see [Model.unconfirmed]). */
private const val RESTRICTED = "These settings change only once an account that was already on this phone is unlocked too."

/** "Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026". */
private fun planText(p: PlanInfo): String {
    val name = p.name.replaceFirstChar { it.uppercase() }
    val until = p.until ?: return name
    return "$name, ${if (p.lapsed) "ended" else "until"} ${dayText(until.toLong())}"
}

/** What deleting the account does to its plan, and to its subscription wherever it was bought. */
private fun deletePlanText(billed: String?): String = when (billed) {
    "play" -> "Its plan ends with it, but its Google Play subscription doesn't: cancel it first under Manage subscription, or it keeps renewing."
    "apple" -> "Its plan ends with it, but its App Store subscription doesn't: cancel it first under Manage subscription, or it keeps renewing."
    else -> "Its plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with."
}

/** Google Play requires its own billing in apps it installed, so the link to pay outside the app shows only in other installs (F-Droid, a downloaded APK). */
fun linksOut(context: Context): Boolean {
    val pm = context.packageManager
    val from = runCatching {
        if (Build.VERSION.SDK_INT >= 30) pm.getInstallSourceInfo(context.packageName).installingPackageName
        else @Suppress("DEPRECATION") pm.getInstallerPackageName(context.packageName)
    }.getOrElse { return false }
    return from != "com.android.vending"
}

@Composable
private fun ChangePasswordDialog(known: KnownAccount, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    var old by remember { mutableStateOf("") }
    var new by remember { mutableStateOf("") }
    var reveal by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        // Not while it runs: its error would have nowhere to show.
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Change password") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Field("Current password", old, { old = it }, kind = Input.Password)
                Field("New password", new, { new = it }, kind = Input.Password, revealed = reveal, trailing = {
                    Row {
                        IconButton(onClick = { reveal = !reveal }) {
                            Icon(if (reveal) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (reveal) "Hide password" else "Show password", tint = P.muted)
                        }
                        GenerateOne(GenScope.Account) { new = it; reveal = true }
                    }
                })
                StrengthMeter(new)
                Text("Your other devices sign in again with the new password. Your Secret Key stays the same.", color = P.muted, style = MaterialTheme.typography.bodySmall)
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && old.isNotEmpty() && passwordStrength(new).level >= 1u, onClick = {
                val sk = model.vault.secretKey(known.id) ?: run { error = "This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."; return@TextButton }
                busy = true
                val (o, n) = old to new
                model.act {
                    try {
                        model.call { it.changePassword(known.id, sk, o, n) }
                        model.flash("Password changed")
                        // The signup login isn't edited automatically (#1248).
                        model.warn("If your Account vault has a login for this Plaintext account, update its password there too.")
                        onDismiss()
                    } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                }
            }) { if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text("Change") }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Cancel") } },
    )
}

/** Deletes the account on its server for good, as `plaintext account delete` does (DESIGN "Deleting an account"), then forgets it here. */
@Composable
private fun DeleteAccountDialog(known: KnownAccount, sk: String, plan: PlanInfo?, onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    var password by remember { mutableStateOf("") }
    var limited by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(known.id) { limited = runCatching { model.call { it.storageLimited(known.id) } }.getOrDefault(false) }
    fun delete() {
        if (busy || password.isEmpty()) return
        busy = true
        error = null
        val pw = password
        model.act {
            try {
                model.call { it.deleteAccount(known.id, sk, pw) }
                onDismiss()
                // Its screen closes itself once the account is gone.
                model.signOut(known.id, deleted = true)
                model.flash("Deleted ${known.name}")
            } catch (e: Exception) { error = errorText(e) } finally { busy = false }
        }
    }
    AlertDialog(
        // Not while it runs: its error would have nowhere to show.
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Delete account") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("This deletes ${known.name} for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults you share stay with the other members. Nobody can undo this or recover the data.", color = P.fg)
                if (plan != null) Text(deletePlanText(plan.billed), color = P.fg)
                if (limited) Text("A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this device can open it: then your account can't be deleted until one of them has room or you remove them.", color = P.muted, style = MaterialTheme.typography.bodySmall)
                Field("Password", password, { password = it }, kind = Input.Password, onDone = { delete() })
                Text("Enter this account's password to confirm.", color = P.muted, style = MaterialTheme.typography.bodySmall)
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && password.isNotEmpty(), onClick = { delete() }) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text("Delete", color = P.danger)
            }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Cancel") } },
    )
}

/**
 * Add a device, either way round. The new device shows a code (DESIGN "Signing in by showing a code"): scan it, check
 * who asks, and after a fresh biometric check this device seals the username and Secret Key to it; the new device still
 * needs the password. Or this device shows its own sign-in QR (server, username and Secret Key) for the new one to scan:
 * it shows only after a fresh biometric check when the phone has one, and hides itself after a minute (audit finding
 * 15). Screenshots are blocked app-wide.
 */
@Composable
fun AddDeviceScreen(account: String) {
    val context = LocalContext.current
    val model = context.model
    val known = model.known(account)
    var code by remember { mutableStateOf<String?>(null) }
    var scanning by remember { mutableStateOf(false) }
    var ask by remember { mutableStateOf<PairingAsk?>(null) }
    LaunchedEffect(code) { if (code != null) { delay(60_000); code = null } }
    fun secretKey(): String? = model.vault.secretKey(account) ?: run { model.say("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."); null }
    fun withOwner(title: String, then: () -> Unit) {
        if (Vault.canPrompt(context)) promptBiometrics(context as FragmentActivity, title, negative = "Cancel") { then() } else then()
    }
    fun show() {
        val sk = secretKey() ?: return
        withOwner("Show the sign-in code") { code = runCatching { model.core.addDeviceCode(account, sk) }.getOrElse { model.show(it); null } }
    }
    if (scanning) {
        BackHandler { scanning = false }
        Screen("Scan the new device's code", onBack = { scanning = false }, close = true) { m ->
            Column(m) {
                Scanner("On the new device, choose Sign in, then Show a code to scan.") { c ->
                    if (!isPairingCode(c)) return@Scanner "That isn't a code from a new device's sign-in screen."
                    scanning = false
                    model.act("pair/$account") { ask = model.call { it.pairingRequest(account, c) } }
                    null
                }
            }
        }
        return
    }
    ask?.let { a ->
        val device = a.device()
        val ip = a.ip()
        AlertDialog(
            onDismissRequest = { ask = null },
            title = { Text("Sign in $device as ${known?.name ?: "you"}?") },
            text = {
                Text(
                    "Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account. " +
                        "That device gets your username and Secret Key, and still needs your password." + (if (ip.isNotEmpty()) " It asked from $ip." else ""),
                )
            },
            confirmButton = {
                TextButton(modifier = Modifier.unobscured(), onClick = {
                    ask = null
                    val sk = secretKey() ?: return@TextButton
                    withOwner("Sign in $device") {
                        model.act("pair/$account") {
                            model.call { it.answerPairing(a, sk) }
                            model.flash("$device is signing in: type your password there")
                        }
                    }
                }) { Text("Sign it in") }
            },
            dismissButton = { TextButton(onClick = { ask = null }) { Text("Cancel") } },
        )
    }
    Screen("Add a device", onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(20.dp)) {
            Text("On the new device, choose Sign in, then Show a code to scan, and scan it here.", color = P.muted)
            PrimaryButton("Scan a code on the new device", { scanning = true }, busy = "pair/$account" in model.running)
            Text("Or show this device's code for the new one to scan: choose Scan from another device there. This code holds your Secret Key, so only show it to your own devices.", color = P.muted)
            val c = code
            if (c != null) {
                QrImage(c, 260.dp, "Sign-in code")
                Text("It hides itself in a minute.", color = P.muted, style = MaterialTheme.typography.bodySmall)
            } else {
                SecondaryButton("Show the code", ::show)
            }
        }
    }
}

@Composable
fun PeopleScreen(account: String) {
    val context = LocalContext.current
    val model = context.model
    val info = model.account(account)
    var users by remember { mutableStateOf<List<UserData>>(emptyList()) }
    var invite by remember { mutableStateOf<String?>(null) }
    var loaded by remember { mutableStateOf(false) }
    suspend fun load() {
        if (info?.admin == true) users = runCatching { model.call { it.users(account) } }.getOrElse { model.show(it); emptyList() }
        loaded = true
    }
    LaunchedEffect(account) { load() }
    Screen("People", onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            PrimaryButton("Invite someone", { model.act("invite/$account") { invite = model.call { it.invite(account) } } }, busy = "invite/$account" in model.running)
            Text("An invite works once. It carries your fingerprint, so the person you invite and you are verified to each other.", color = P.muted, style = MaterialTheme.typography.bodySmall)
            invite?.let { inv ->
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    QrImage(inv, 220.dp, "Invite code")
                    CodeBlock(inv, style = MaterialTheme.typography.bodySmall)
                    SecondaryButton("Share invite", {
                        model.external = true
                        context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, inv), null))
                    })
                }
            }
            if (info?.admin == true) {
                Text("Everyone on this server", color = P.muted, style = MaterialTheme.typography.labelLarge)
                Group {
                    if (!loaded) Loading()
                    users.filter { it.username != info.username }.forEach { u ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(u.username, color = if (u.disabled) P.muted else P.fg)
                                if (u.isAgent) Text("agent of ${u.owner ?: ""}", color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            if (u.disabled) Text("Disabled", color = P.muted, modifier = Modifier.padding(end = 12.dp))
                            else TextButton(onClick = { model.act("disable/$account/${u.username}") { model.call { it.disableUser(account, u.username) }; load() } }) { Text("Disable", color = P.danger) }
                        }
                    }
                }
            }
        }
    }
}

/** 1Password (.1pux), Bitwarden (.json) or CSV, parsed by the Rust importers, or straight from another app through Credential Exchange. */
@Composable
fun ImportScreen() {
    val context = LocalContext.current
    val model = context.model
    var format by remember { mutableStateOf(ImportFormat.ONE_PUX) }
    var account by remember { mutableStateOf(model.accounts.firstOrNull()?.id ?: "") }
    var busy by remember { mutableStateOf(false) }
    var done by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        busy = true
        error = null
        done = null
        val (f, a) = format to account
        model.act {
            try {
                val bytes = withContext(Dispatchers.IO) { context.contentResolver.openInputStream(uri)?.use { it.readBytes() } } ?: throw UserError("Couldn't read that file.")
                val r = model.call { it.importItems(a, f, bytes, null) }
                bytes.fill(0)
                done = "Imported ${r.items} items." + if (f == ImportFormat.ONE_PUX) " 1Password's export file doesn't include passkeys. To bring them over, use Import from another app." else ""
                error = r.warning
                model.reload()
            } catch (e: Exception) { error = errorText(e) } finally { busy = false }
        }
    }
    val lockedMidImport = "Plaintext locked before the other app's items could be imported. Choose Import from another app again."
    // Another password manager on this phone hands its items over through the system's sheet, passkeys included.
    fun fromApp() {
        busy = true
        error = null
        done = null
        val a = account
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
                    else model.show(e, "Choose Import from another app again.")
                    return@act
                } finally { bytes.fill(0) }
                model.flash("Imported ${r.items} items.")
                r.warning?.let(model::say)
                model.reload()
            } catch (_: ImportCredentialsCancellationException) {
            } catch (_: ImportCredentialsNoExportOptionException) {
                error = "No app on this phone offers its passwords for import. Update your old password manager, or export a file from it and choose its format above."
            } catch (_: ImportCredentialsException) {
                // On the main screen: the person may have stayed in the other app past auto-lock, which closes this one.
                model.say("Credential Exchange isn't available right now. Try again, or export a file from your old password manager and import it here.")
            } catch (e: Exception) {
                model.show(e)
            } finally { busy = false }
        }
    }
    Screen("Import", onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("From", color = P.muted, style = MaterialTheme.typography.labelLarge)
            Group {
                ChoiceRow("Format", format.ordinal, listOf(0 to "1Password (.1pux)", 1 to "Bitwarden (.json)", 2 to "CSV (Chrome, Firefox, Safari, others)", 3 to "Credential Exchange (.json)")) { format = ImportFormat.entries[it] }
                if (model.accounts.size > 1) {
                    ChoiceRow("Account", model.accounts.indexOfFirst { it.id == account }, model.accounts.mapIndexed { i, a -> i to accountLabel(a.server, a.username) }) { account = model.accounts[it].id }
                }
            }
            Text(if (format == ImportFormat.CXF) "Items go into your default vault." else "Items go into vaults with the same names as in your old password manager.", color = P.muted, style = MaterialTheme.typography.bodySmall)
            Note("Export unencrypted from your old password manager, import here, then delete the export file.")
            PrimaryButton("Choose file…", { model.external = true; pick.launch(arrayOf("*/*")) }, busy = busy, enabled = account.isNotEmpty())
            Text("From another app", color = P.muted, style = MaterialTheme.typography.labelLarge)
            Text("Password managers that support Credential Exchange, such as 1Password, Bitwarden and Google Password Manager, can move your passwords and passkeys here directly, without an export file. Items go into your default vault.", color = P.muted, style = MaterialTheme.typography.bodySmall)
            SecondaryButton("Import from another app", { fromApp() }, enabled = !busy && account.isNotEmpty())
            done?.let { Text(it, color = P.accent, fontWeight = FontWeight.SemiBold) }
            ErrorNote(error)
            Spacer(Modifier.size(8.dp))
        }
    }
}

/** Unencrypted Bitwarden JSON, like `plaintext export`. */
@Composable
fun ExportScreen() {
    val context = LocalContext.current
    val model = context.model
    val vaults = model.vaults.filter { it.role != null }
    // The vault's account and id, not its place in a list a sync can reorder; empty for every vault.
    var choice by rememberSaveable { mutableStateOf("") }
    var done by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // Made before the picker opens, so a failure never leaves (or deletes) a file there.
    var pending by remember { mutableStateOf<ByteArray?>(null) }
    // Set on the tap itself: `pending` arrives only after the export, too late to stop a second tap.
    var busy by remember { mutableStateOf(false) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        busy = false
        val bytes = pending ?: return@rememberLauncherForActivityResult
        pending = null
        if (uri == null) { bytes.fill(0); return@rememberLauncherForActivityResult }
        model.act {
            try {
                withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri, "wt")?.use { it.write(bytes) } } ?: throw UserError("Couldn't save the file there. Try another place.")
                done = true
            } catch (e: Exception) { error = errorText(e) } finally { bytes.fill(0) }
        }
    }
    Screen("Export", onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Group {
                ChoiceRow("Export", if (choice.isEmpty()) 0 else vaults.indexOfFirst { "${it.accountId}/${it.id}" == choice }.let { if (it < 0) -1 else it + 1 }, listOf(0 to "Every vault") + vaults.mapIndexed { i, v ->
                    i + 1 to if (model.accounts.size > 1) "${v.name} (${model.account(v.accountId)?.username ?: ""})" else v.name
                }) { choice = vaults.getOrNull(it - 1)?.let { v -> "${v.accountId}/${v.id}" } ?: "" }
            }
            Text("A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings.", color = P.muted, style = MaterialTheme.typography.bodySmall)
            Note("The file isn't encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it.")
            if (choice.isEmpty() && model.lockedAccounts.isNotEmpty()) {
                Note("Locked accounts aren't in it: ${model.lockedAccounts.joinToString { it.name }}. Unlock them first to include them.", icon = Icons.Rounded.Lock)
            }
            PrimaryButton("Save file…", {
                val (a, v) = choice.split("/").takeIf { it.size == 2 }.let { it?.first() to it?.last() }
                done = false
                error = null
                busy = true
                model.act {
                    try {
                        pending?.fill(0)
                        pending = model.call { it.exportItems(a, v) }
                        model.external = true
                        save.launch("Plaintext export.json")
                    } catch (e: Exception) {
                        pending?.fill(0)
                        pending = null
                        model.external = false
                        busy = false
                        error = errorText(e)
                    }
                }
            }, enabled = model.accounts.isNotEmpty(), busy = busy)
            if (done) Text("Saved.", color = P.accent, fontWeight = FontWeight.SemiBold)
            ErrorNote(error)
            Spacer(Modifier.size(8.dp))
        }
    }
}
