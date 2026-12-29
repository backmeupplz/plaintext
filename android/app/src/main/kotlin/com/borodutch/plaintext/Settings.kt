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
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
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
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.PairingAsk
import uniffi.plaintext_ffi.PlanInfo
import uniffi.plaintext_ffi.SessionData
import uniffi.plaintext_ffi.UserData
import uniffi.plaintext_ffi.defaultLinkPage
import uniffi.plaintext_ffi.isPairingCode
import uniffi.plaintext_ffi.passwordStrength
import uniffi.plaintext_ffi.serverInfo
import uniffi.plaintext_ffi.setNewLoginsExact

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
fun SwitchRow(title: String, checked: Boolean, enabled: Boolean = true, note: String? = null, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).toggleable(checked, enabled = enabled, role = Role.Switch, onValueChange = onChange).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(vertical = if (note == null) 0.dp else 8.dp)) {
            Text(title, color = if (enabled) P.fg else P.muted)
            if (note != null) Text(note, color = P.muted, style = MaterialTheme.typography.bodySmall)
        }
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
        TabTitle(t("Settings"))
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(t("Accounts"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
            Group {
                model.known.forEach { k ->
                    val info = model.account(k.id)
                    NavRow(k.username, when { info == null -> "${k.host} · ${t("Locked")}"; info.pending -> "${k.host} · ${t("Changes waiting to sync")}"; else -> k.host }, Icons.Rounded.Person) { model.open(Route.Account(k.id)) }
                }
                NavRow(t("Add account"), icon = Icons.Rounded.Add) { model.open(Route.AddAccount) }
            }
            Group {
                NavRow(t("Security"), t("Auto-lock, biometrics, clipboard"), Icons.Rounded.Security) { model.open(Route.Security) }
                AutofillRow()
                PasskeysRow()
                NavRow(t("Vaults and sharing"), icon = Icons.Rounded.Group) { model.open(Route.Vaults) }
                NavRow(t("Agents"), icon = Icons.Rounded.Memory) { model.open(Route.Agents); model.syncAll() }
                NavRow(t("Import from 1Password, Bitwarden, CSV or Credential Exchange"), icon = Icons.Rounded.Download) { model.openImport() }
                NavRow(t("Export to a Bitwarden file"), icon = Icons.Rounded.Upload) { model.open(Route.Export) }
            }
            Group {
                var recent by remember { mutableStateOf(model.vault.sortRecent) }
                SwitchRow(t("Sort by recently changed"), recent) { recent = it; model.vault.sortRecent = it; model.reload() }
                // Off deletes every account's icons, so not while only accounts added on the lock screen are open.
                var exact by remember { mutableStateOf(model.vault.newExact) }
                SwitchRow(t("New logins fill only on their subdomain"), exact, enabled = !model.restricted, note = t("You can change it for each login. Logins you already have stay as they are.")) { exact = it; model.vault.newExact = it; setNewLoginsExact(it) }
                SwitchRow(t("Website icons"), model.siteIcons, enabled = !model.restricted) { model.useSiteIcons(it) }
                Text(t("Get each site's icon from the site. Those sites, and your network, can see which ones you have accounts with."),
                    color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(start = 12.dp, end = 12.dp, bottom = 8.dp))
                LanguageRow()
            }
            Text(t("Share links"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
            var page by remember { mutableStateOf(model.vault.linkPage.ifEmpty { defaultLinkPage() }) }
            if (model.restricted) {
                LabeledValue(t("Link page"), page)
                Note(restricted, P.muted)
            } else {
                Field(t("Link page"), page, { page = it; model.vault.linkPage = it.trim() }, kind = Input.Url, mono = true,
                    note = t("The page that opens shared links. If you host your own copy, put its address here; never host it on your vault server."))
                if (page != defaultLinkPage()) TextButton(onClick = { page = defaultLinkPage(); model.vault.linkPage = "" }) { Text(t("Use getplaintext.org")) }
            }
            Text(t("About"), color = P.muted, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
            val context = LocalContext.current
            Group {
                Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(t("Version"), color = P.fg, modifier = Modifier.weight(1f)); Text(BuildConfig.VERSION_NAME, color = P.muted)
                }
                // Each server's version (`/v1/info`): absent while checking, null when it didn't answer.
                val servers = model.known.map { it.server }.distinct().sorted()
                var versions by remember { mutableStateOf(mapOf<String, String?>()) }
                LaunchedEffect(servers) {
                    // A retry says "Checking…" again while it runs.
                    versions = versions.filterValues { it != null }
                    servers.filter { it !in versions }.forEach { s ->
                        launch {
                            val v = runCatching { model.call { serverInfo(s) }.version }.getOrNull()
                            // A newer run took over: this one's failure isn't its answer.
                            ensureActive()
                            versions = versions + (s to v)
                        }
                    }
                }
                servers.forEach { s ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(if (servers.size > 1) t("Server {host}", "host" to s.substringAfter("://")) else t("Server version"), color = P.fg, modifier = Modifier.weight(1f))
                        Text(if (s in versions) versions[s] ?: t("Not reachable") else t("Checking…"), color = P.muted)
                    }
                }
                NavRow(t("Send feedback…")) { model.sendFeedback() }
                NavRow(t("Source code")) { openUrl(context, "https://github.com/backmeupplz/plaintext") }
                NavRow("getplaintext.org") { openUrl(context, "https://getplaintext.org") }
            }
            Text(t("Plaintext uses post-quantum cryptography: vault keys are sealed with ML-KEM-768 + X25519, signatures use ML-DSA-65 + Ed25519, and HTTPS offers X25519MLKEM768. Your vaults are encrypted on your devices, and Plaintext Cloud or your own server keeps them only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server does see usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            PrimaryButton(t("Lock now"), { model.lock() }, icon = Icons.Rounded.Lock, modifier = Modifier.padding(vertical = 16.dp))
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
        t("Autofill"),
        if (on) t("On. In Chrome and other Chromium browsers, also turn on Settings → Autofill services → Autofill using another service") else t("Fill passwords in apps and browsers"),
        Icons.Rounded.Password,
    ) {
        // Asking again would return at once, with nothing on screen.
        if (on) return@NavRow model.say(t("Plaintext is your Autofill service. To switch to another one, look for Autofill service in the system settings."))
        model.external = true
        // Some phones' builds lack the screen.
        runCatching { pick.launch(Intent(android.provider.Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE, Uri.parse("package:${context.packageName}"))) }
            .onFailure { model.external = false; model.say(t("This phone doesn't let apps turn on Autofill. Look for Autofill service in the system settings.")) }
    }
    // Android 11+: off brings back the dropdown, for a keyboard that asks for chips and then doesn't show them.
    if (on && Build.VERSION.SDK_INT >= 30) {
        var inline by remember { mutableStateOf(model.vault.inlineAutofill) }
        SwitchRow(t("Show logins in the keyboard"), inline) { inline = it; model.vault.inlineAutofill = it }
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
    NavRow(t("Passkeys"), if (on) t("On. Sign in with passkeys from Plaintext, and save new ones in it") else t("Sign in with passkeys in apps and browsers"), Icons.Rounded.Key) {
        if (on) return@NavRow model.say(t("Plaintext gives your passkeys to apps and browsers. To turn it off, look for Passwords, passkeys and accounts in the system settings."))
        model.external = true
        runCatching { context.startActivity(Intent(android.provider.Settings.ACTION_CREDENTIAL_PROVIDER, Uri.parse("package:${context.packageName}"))) }
            .onFailure { model.external = false; model.say(t("Look for Passwords, passkeys and accounts in the system settings, and turn on Plaintext there.")) }
    }
}

@Composable
fun SecurityScreen() {
    val context = LocalContext.current
    val model = context.model
    var autoLock by remember { mutableStateOf(model.vault.autoLockMinutes) }
    var clip by remember { mutableStateOf(model.vault.clipboardSeconds) }
    var minimize by remember { mutableStateOf(model.vault.minimizeAfterCopy) }
    var bio by remember { mutableStateOf(model.vault.biometrics && Vault.biometricsAvailable(context)) }
    var screenLock by remember { mutableStateOf(model.vault.screenLock && Vault.screenLockAvailable(context)) }
    var history by remember { mutableStateOf(false) }
    val open = !model.restricted
    if (history) HistorySheet { history = false }
    Screen(t("Security"), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!open) Note(restricted, P.muted)
            Group {
                ChoiceRow(t("Auto-lock"), autoLock, listOf(0 to t("Immediately"), 1 to t("After 1 minute"), 5 to t("After 5 minutes"), 10 to t("After 10 minutes"), 60 to t("After 1 hour"), 480 to t("After 8 hours"), Vault.ON_DEVICE_LOCK to t("When this device locks")), open) {
                    autoLock = it; model.vault.autoLockMinutes = it
                }
                // Off while a change is stored: turning it on makes the biometric key, which can take seconds.
                SwitchRow(t("Unlock with your {name}", "name" to Vault.biometricName(context)), bio, enabled = open && Vault.biometricsAvailable(context) && Model.BIOMETRICS !in model.running) { on -> bio = on; model.unlockChanged(biometrics = on) }
                if (Build.VERSION.SDK_INT >= 30) SwitchRow(
                    t("Unlock with your screen lock"), screenLock, enabled = open && Vault.screenLockAvailable(context) && Model.BIOMETRICS !in model.running,
                    note = if (Vault.screenLockAvailable(context)) t("Anyone who knows this phone's PIN, pattern or password can then open your vaults.") else t("Set up a screen lock in Android's settings to unlock with it."),
                ) { on -> screenLock = on; model.unlockChanged(screenLock = on) }
                ChoiceRow(t("Clear copied secrets"), clip, listOf(30 to t("After 30 seconds"), 90 to t("After 90 seconds"), 300 to t("After 5 minutes")), open) {
                    clip = it; model.vault.clipboardSeconds = it
                }
                SwitchRow(t("Minimize after copying"), minimize, open, t("After you use a copy button, Plaintext minimizes, so you can paste right away. Pressing the field itself only copies.")) { minimize = it; model.vault.minimizeAfterCopy = it }
                if (open) NavRow(t("Generator history"), t("Passwords and usernames you generated and used")) { history = true }
            }
            Text(
                t("Plaintext also locks when the screen turns off, and it never appears in screenshots, screen recordings or the recent apps view.") +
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
                .onSuccess { model.flash(t("Emergency Kit saved")) }.onFailure { model.say(t("Couldn't save the Emergency Kit there. Try another place.")) }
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
                    LabeledValue(t("Username"), known.username)
                    LabeledValue(t("Server"), known.server)
                    if (info != null) LabeledValue(t("Your fingerprint"), info.fingerprint)
                    if (info?.admin == true) Text(t("Server admin"), color = P.muted)
                }
            }
            info?.plan?.let { plan ->
                Group {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        LabeledValue(t("Plan"), planText(plan), mono = false)
                        if (plan.lapsed) Text(t("This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait on this device until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                    }
                    val play = model.play
                    if (play != null && plan.play.isNotEmpty()) {
                        val offers by produceState<List<Play.Offer>?>(null, plan.play) { value = play.offers(plan.play) }
                        offers?.forEach { o ->
                            NavRow(o.title, t("With Google Play")) { model.act("play/buy") { play.buy(context as Activity, o, plan.buyer) } }
                        }
                        if (offers?.isEmpty() == true) Text(t("Google Play can't sell the plan on this device right now. Check that the Play Store is signed in and up to date, then open this screen again."), color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = 12.dp))
                    }
                    val url = plan.checkout?.takeIf { it.startsWith("https://") }
                    if (url != null && canPay) NavRow(t("Subscribe"), t("Pay at {host}", "host" to Uri.parse(url).host)) {
                        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
                            .onFailure { model.say(t("No app on this phone can open the payment page. Install a web browser, then try again.")) }
                    }
                    // Stripe's portal only where paying outside Google Play is allowed, like Subscribe.
                    val manage = plan.manage?.takeIf { it.startsWith("https://") && (plan.billed != "stripe" || canPay) }
                    if (manage != null) NavRow(t("Manage subscription"), t("At {host}", "host" to Uri.parse(manage).host)) {
                        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(manage))) }
                            .onFailure { model.say(t("No app on this phone can open the subscription page. Install a web browser, then try again.")) }
                    }
                }
            }
            if (info == null) {
                Text(t("Locked"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                if (keyStep && model.keyPage != null) KeyStep { model.finishUnlock(it) }
                else {
                    Field(t("Password"), password, { password = it }, kind = Input.Password)
                    PrimaryButton(t("Unlock"), {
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
                    NavRow(t("Add a device"), t("Sign in another device by scanning its code, or show yours")) { model.push(Route.AddDevice(account)) }
                    if (sk != null) {
                        NavRow(t("Save the Emergency Kit as PDF")) { model.external = true; saveKit.launch("Plaintext Emergency Kit - ${known.username}.pdf") }
                        NavRow(t("Print the Emergency Kit")) { EmergencyKit.print(context, sk, known.server, known.username) }
                        NavRow(t("Copy the Emergency Kit as text"), t("For a password manager")) { model.copy(EmergencyKit.text(sk, known.server, known.username), t("Emergency Kit")) }
                    }
                    NavRow(t("Change password")) { changing = true }
                    NavRow(t("Share links"), t("See the ones you made, and delete them")) { model.push(Route.Links(account)) }
                    if (info.admin || open) NavRow(t("People"), if (info.admin) t("Invite, disable and delete people") else t("Invite someone")) { model.push(Route.People(account)) }
                    if (teams) NavRow(t("Team"), t("Pay for your family or team")) { model.push(Route.Team(account)) }
                }
                Text(t("Devices"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                Group {
                    if (!loaded) Loading()
                    sessions.forEach { s ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(s.device, color = P.fg)
                                Text(if (s.current) t("This device") else t("Since {date}", "date" to dayText(s.created.toLong())), color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            if (!s.current) TextButton(onClick = { model.act("session/${s.id}") { model.call { it.endSession(account, s.id) }; load() } }) { Text(t("Sign out"), color = P.danger) }
                        }
                    }
                }
                SigninKeysSection(account)
            }
            if (model.maySignOut(account)) TextButton(onClick = { confirmSignOut = true }) { Text(t("Sign out of this account"), color = P.danger) }
            if (info != null) TextButton(onClick = {
                if (sk == null) model.say(t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.")) else deleting = true
            }) { Text(t("Delete account"), color = P.danger) }
        }
    }
    if (changing) ChangePasswordDialog(known) { changing = false }
    if (deleting && sk != null) DeleteAccountDialog(known, sk, info?.plan) { deleting = false }
    if (confirmSignOut) AlertDialog(
        onDismissRequest = { confirmSignOut = false },
        title = { Text(t("Sign out of {name}?", "name" to known.name)) },
        text = { Text(t("This device forgets the account and its copies. You'll need your Emergency Kit to sign in again.")) },
        confirmButton = {
            TextButton(onClick = {
                confirmSignOut = false
                // Locked, with a stored session: a fingerprint lets it end on the server too.
                if (info == null && model.vault.hasSession(account) && model.vault.unlockWith != 0) {
                    promptBiometrics(
                        context as FragmentActivity, t("Sign out of {name}", "name" to known.name), subtitle = t("Also ends this device's session on the server"), allow = model.vault.unlockWith,
                        negative = t("Skip"), onNegative = { model.pop(); model.signOut(account) },
                    ) { model.pop(); model.signOut(account, withStored = true) }
                } else {
                    model.pop()
                    model.signOut(account)
                }
            }) { Text(t("Sign out"), color = P.danger) }
        },
        dismissButton = { TextButton(onClick = { confirmSignOut = false }) { Text(t("Cancel")) } },
    )
}

/** Why app-wide settings can't change: only accounts added from the lock screen are open (see [Model.unconfirmed]). */
private val restricted get() = t("These settings change only once an account that was already on this phone is unlocked too.")

/** "Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026". */
private fun planText(p: PlanInfo): String {
    // The plans' names, for the translations: t("Trial"), t("Personal"), t("Team")
    val name = t(p.name.replaceFirstChar { it.uppercase() })
    val until = p.until ?: return name
    val day = dayText(until.toLong())
    return if (p.lapsed) t("{plan}, ended {date}", "plan" to name, "date" to day) else t("{plan}, until {date}", "plan" to name, "date" to day)
}

/** What deleting the account does to its plan, and to its subscription wherever it was bought. */
private fun deletePlanText(billed: String?): String = when (billed) {
    "play" -> t("Its plan ends with it, but its Google Play subscription doesn't: cancel it first under Manage subscription, or it keeps renewing.")
    "apple" -> t("Its plan ends with it, but its App Store subscription doesn't: cancel it first under Manage subscription, or it keeps renewing.")
    else -> t("Its plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with.")
}

/**
 * Google Play requires its own billing in apps it installed, so the link to pay outside the app shows only in other
 * installs (a downloaded APK), and always in the build without Google's libraries (F-Droid).
 */
fun linksOut(context: Context): Boolean {
    if (!BuildConfig.PLAY) return true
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
    HoldLinks(busy)
    AlertDialog(
        // Not while it runs: its error would have nowhere to show.
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(t("Change password")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Field(t("Current password"), old, { old = it }, kind = Input.Password)
                Field(t("New password"), new, { new = it }, kind = Input.Password, revealed = reveal, trailing = {
                    Row {
                        IconButton(onClick = { reveal = !reveal }) {
                            Icon(if (reveal) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (reveal) t("Hide password") else t("Show password"), tint = P.muted)
                        }
                        GenerateOne(GenScope.Account) { new = it; reveal = true }
                    }
                })
                StrengthMeter(new)
                Text(t("Your other devices sign in again with the new password. Your Secret Key stays the same."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && old.isNotEmpty() && passwordStrength(new).level >= 1u, onClick = {
                val sk = model.vault.secretKey(known.id) ?: run { error = t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit."); return@TextButton }
                busy = true
                val (o, n) = old to new
                model.act {
                    try {
                        model.call { it.changePassword(known.id, sk, o, n) }
                        model.flash(t("Password changed"))
                        // The signup login isn't edited automatically (#1248).
                        model.warn(t("If your Account vault has a login for this Plaintext account, update its password there too."))
                        onDismiss()
                    } catch (e: Exception) { error = errorText(e) } finally { busy = false }
                }
            }) { if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(t("Change")) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(t("Cancel")) } },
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
                model.flash(t("Deleted {name}", "name" to known.name))
            } catch (e: Exception) { error = errorText(e) } finally { busy = false }
        }
    }
    HoldLinks(busy)
    AlertDialog(
        // Not while it runs: its error would have nowhere to show.
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(t("Delete account")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(t("This deletes {account} for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults you share stay with the other members. Nobody can undo this or recover the data.", "account" to known.name), color = P.fg)
                if (plan != null) Text(deletePlanText(plan.billed), color = P.fg)
                if (limited) Text(t("A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this device can open it: then your account can't be deleted until one of them has room or you remove them."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                Field(t("Password"), password, { password = it }, kind = Input.Password, onDone = { delete() })
                Text(t("Enter this account's password to confirm."), color = P.muted, style = MaterialTheme.typography.bodySmall)
                ErrorNote(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && password.isNotEmpty(), onClick = { delete() }) {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(t("Delete"), color = P.danger)
            }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(t("Cancel")) } },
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
    fun secretKey(): String? = model.vault.secretKey(account) ?: run { model.say(t("This device lost its copy of the Secret Key. Sign in again with your Emergency Kit.")); null }
    fun withOwner(title: String, then: () -> Unit) {
        if (Vault.canPrompt(context)) promptBiometrics(context as FragmentActivity, title, negative = t("Cancel")) { then() } else then()
    }
    fun show() {
        val sk = secretKey() ?: return
        withOwner(t("Show the sign-in code")) { code = runCatching { model.core.addDeviceCode(account, sk) }.getOrElse { model.show(it); null } }
    }
    if (scanning) {
        BackHandler { scanning = false }
        Screen(t("Scan the new device’s code"), onBack = { scanning = false }, close = true) { m ->
            Column(m) {
                Scanner(t("On the new device, choose Sign in, then Show a code to scan.")) { c ->
                    if (!isPairingCode(c)) return@Scanner t("That isn't a code from a new device's sign-in screen.")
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
            title = { Text(if (known != null) t("Sign in {device} as {name}?", "device" to device, "name" to known.name) else t("Sign in {device} as you?", "device" to device)) },
            text = {
                Text(
                    t("Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account. That device gets your username and Secret Key, and still needs your password.") +
                        (if (ip.isNotEmpty()) " " + t("It asked from {ip}.", "ip" to ip) else ""),
                )
            },
            confirmButton = {
                TextButton(modifier = Modifier.unobscured(), onClick = {
                    ask = null
                    val sk = secretKey() ?: return@TextButton
                    withOwner(t("Sign in {device}", "device" to device)) {
                        model.act("pair/$account") {
                            model.call { it.answerPairing(a, sk) }
                            model.flash(t("{device} is signing in: type your password there", "device" to device))
                        }
                    }
                }) { Text(t("Sign it in")) }
            },
            dismissButton = { TextButton(onClick = { ask = null }) { Text(t("Cancel")) } },
        )
    }
    Screen(t("Add a device"), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(20.dp)) {
            Text(t("On the new device, choose Sign in, then Show a code to scan, and scan it here."), color = P.muted)
            PrimaryButton(t("Scan a code on the new device"), { scanning = true }, busy = "pair/$account" in model.running)
            Text(t("Or show this device's code. On the new one, choose Scan your Emergency Kit or another device."), color = P.muted)
            Text(t("That code holds your Secret Key, so only show it to your own devices."), color = P.muted)
            val c = code
            if (c != null) {
                QrImage(c, 260.dp, t("Sign-in code"))
                Text(t("Scan this only with the Plaintext app. It holds your Secret Key."), fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                Text(t("It hides itself in a minute."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            } else {
                SecondaryButton(t("Show the code"), ::show)
            }
        }
    }
}

/** The admin deletes someone's disabled account for good (UI.md "People"), with the admin's own password. */
@Composable
private fun DeleteUserDialog(account: String, admin: String, user: UserData, onDone: (Boolean) -> Unit) {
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
                Text(t("Enter your own password, the one for {name}, to confirm.", "name" to admin), color = P.muted, style = MaterialTheme.typography.bodySmall)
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

@Composable
fun PeopleScreen(account: String) {
    val context = LocalContext.current
    val model = context.model
    val info = model.account(account)
    var users by remember { mutableStateOf<List<UserData>>(emptyList()) }
    var invite by remember { mutableStateOf<String?>(null) }
    var loaded by remember { mutableStateOf(false) }
    var disabling by remember { mutableStateOf<UserData?>(null) }
    var deleting by remember { mutableStateOf<UserData?>(null) }
    suspend fun load() {
        if (info?.admin == true) users = runCatching { model.call { it.users(account) } }.getOrElse { model.show(it); emptyList() }
        loaded = true
    }
    LaunchedEffect(account) { load() }
    disabling?.let { u ->
        AlertDialog(
            onDismissRequest = { disabling = null },
            title = { Text(t("Disable {name}?", "name" to u.username)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (u.isAgent) Text(t("The agent can’t sign in any more. You can enable it again here, or delete it."), color = P.fg)
                    else {
                        Text(t("They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account."), color = P.fg)
                        Text(t("This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back."), color = P.fg)
                    }
                }
            },
            confirmButton = {
                TextButton(modifier = Modifier.unobscured(), onClick = {
                    disabling = null
                    model.act("disable/$account/${u.username}") { model.call { it.disableUser(account, u.username) }; load() }
                }) { Text(t("Disable"), color = P.danger) }
            },
            dismissButton = { TextButton(onClick = { disabling = null }) { Text(t("Cancel")) } },
        )
    }
    deleting?.let { u -> DeleteUserDialog(account, info?.username ?: "", u) { gone -> deleting = null; if (gone) model.act { load() } } }
    Screen(t("People"), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            PrimaryButton(t("Invite someone"), { model.act("invite/$account") { invite = model.call { it.invite(account) } } }, busy = "invite/$account" in model.running)
            Text(t("An invite works once. It carries your fingerprint, so the person you invite and you are verified to each other."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            invite?.let { inv ->
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    QrImage(inv, 220.dp, t("Invite code"))
                    CodeBlock(inv, style = MaterialTheme.typography.bodySmall)
                    SecondaryButton(t("Share invite"), {
                        model.external = true
                        context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, inv), null))
                    })
                }
            }
            if (info?.admin == true) {
                Text(t("Everyone on this server"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                Group {
                    if (!loaded) Loading()
                    users.filter { it.username != info.username }.forEach { u ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(u.username, color = if (u.disabled) P.muted else P.fg, style = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr))
                                if (u.isAgent) Text(t("agent of {name}", "name" to (u.owner ?: "")), color = P.muted, style = MaterialTheme.typography.bodySmall)
                                if (u.disabled) Text(t("Disabled"), color = P.muted, style = MaterialTheme.typography.bodySmall)
                            }
                            val named = { label: String -> Modifier.semantics { contentDescription = label } }
                            if (u.disabled) {
                                TextButton(modifier = named(t("Enable {name}", "name" to u.username)), enabled = "disable/$account/${u.username}" !in model.running, onClick = {
                                    model.act("disable/$account/${u.username}") {
                                        model.call { it.enableUser(account, u.username) }
                                        model.flash(t("{name} can sign in again.", "name" to u.username))
                                        load()
                                    }
                                }) { Text(t("Enable")) }
                                TextButton(modifier = named(t("Delete {name}", "name" to u.username)), onClick = { deleting = u }) { Text(t("Delete"), color = P.danger) }
                            } else TextButton(modifier = named(t("Disable {name}", "name" to u.username)), enabled = "disable/$account/${u.username}" !in model.running, onClick = { disabling = u }) { Text(t("Disable"), color = P.danger) }
                        }
                    }
                }
            }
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
                withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri, "wt")?.use { it.write(bytes) } } ?: throw UserError(t("Couldn't save the file there. Try another place."))
                done = true
            } catch (e: Exception) { error = errorText(e) } finally { bytes.fill(0) }
        }
    }
    Screen(t("Export"), onBack = { model.pop() }) { m ->
        Column(m.verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Group {
                ChoiceRow(t("Export"), if (choice.isEmpty()) 0 else vaults.indexOfFirst { "${it.accountId}/${it.id}" == choice }.let { if (it < 0) -1 else it + 1 }, listOf(0 to t("Every vault")) + vaults.mapIndexed { i, v ->
                    i + 1 to if (model.accounts.size > 1) "${vaultName(v.name)} (${model.account(v.accountId)?.username ?: ""})" else vaultName(v.name)
                }) { choice = vaults.getOrNull(it - 1)?.let { v -> "${v.accountId}/${v.id}" } ?: "" }
            }
            Text(t("A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            Note(t("The file isn’t encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it."))
            if (choice.isEmpty() && model.lockedAccounts.isNotEmpty()) {
                Note(t("Locked accounts aren't in it: {names}. Unlock them first to include them.", "names" to model.lockedAccounts.joinToString { it.name }), icon = Icons.Rounded.Lock)
            }
            PrimaryButton(t("Save file…"), {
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
            if (done) Text(t("Saved."), color = P.accent, fontWeight = FontWeight.SemiBold)
            ErrorNote(error)
            Spacer(Modifier.size(8.dp))
        }
    }
}
