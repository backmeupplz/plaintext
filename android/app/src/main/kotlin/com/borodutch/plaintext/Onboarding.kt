package com.borodutch.plaintext

import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Cloud
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.Face
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Print
import androidx.compose.material.icons.rounded.QrCode
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.RadioButtonUnchecked
import androidx.compose.material.icons.rounded.Save
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material.icons.rounded.Warning
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.plaintext_ffi.LoginResult
import uniffi.plaintext_ffi.ServerInfo
import uniffi.plaintext_ffi.PlaintextException
import uniffi.plaintext_ffi.SignupResult
import uniffi.plaintext_ffi.cloudServer
import uniffi.plaintext_ffi.isPairingCode
import uniffi.plaintext_ffi.normalizeSecretKey
import uniffi.plaintext_ffi.parseDeviceCode
import uniffi.plaintext_ffi.passwordStrength
import uniffi.plaintext_ffi.secretKeyAccount
import uniffi.plaintext_ffi.serverAddress
import uniffi.plaintext_ffi.serverInfo
import uniffi.plaintext_ffi.validUsername

private enum class Step { Server, Create, Kit, Biometrics, Username, ShowCode, SecretKey, Password, Scan }

/** The onboarding state. Lives only as long as the flow (never saved): it holds the password while typed. */
private class Flow {
    val path = mutableStateListOf<Step>()
    var create = true
    var useCloud by mutableStateOf(false)
    var custom by mutableStateOf("")
    var server by mutableStateOf("")
    var info by mutableStateOf<ServerInfo?>(null)
    var username by mutableStateOf("")
    var password by mutableStateOf("")
    var invite by mutableStateOf("")
    var secretKey by mutableStateOf("")
    var signup: SignupResult? = null
    /** Saving the new account's login in its Account vault: whether the kit got attached, or why it failed. */
    var accountLogin by mutableStateOf<Result<Boolean>?>(null)
    var login: LoginResult? = null
    fun go(s: Step) = path.add(s)
    fun back() { if (path.isNotEmpty()) path.removeAt(path.lastIndex) }
}

/** Rust's network message talks about items already on this device, and there are none yet. */
private fun setupError(e: Throwable, typedAddress: Boolean = false) = when {
    e !is PlaintextException.Network -> errorText(e)
    typedAddress -> t("Couldn't reach that server. Check the address, and add http:// if it doesn't use https.")
    else -> t("Couldn't reach the server. Check your connection and try again.")
}

/**
 * Welcome → Server → Create account → Emergency Kit → biometrics, or Welcome → Server → username → Secret Key
 * (scan or type) → password. Also *Add account* from Settings, and with [signIn] the lock screen's sign-in, which
 * starts at Server and leads to signing in, with creating an account as the secondary choice there.
 */
@Composable
fun Onboarding(adding: Boolean = false, signIn: Boolean = false, onClose: (() -> Unit)? = null) {
    val flow = remember { Flow().apply { if (signIn) go(Step.Server) } }
    val step = flow.path.lastOrNull()
    val model = LocalContext.current.model
    // Gone before finishing (say, the app locked on the kit step): the added account keeps its session.
    DisposableEffect(Unit) { onDispose { model.abandonSetup() } }
    // The lock screen's sign-in starts at Server: backing out of it closes.
    val back = { if (flow.path.size > if (signIn) 1 else 0) flow.back() else onClose?.invoke() }
    // The kit and biometrics steps can't be backed out of: the account already exists.
    BackHandler(enabled = step != null || onClose != null) {
        if (step != Step.Kit && step != Step.Biometrics) back()
    }
    val done = { onClose?.invoke(); Unit }
    when (step) {
        null -> Welcome(adding, onClose, flow)
        Step.Server -> ServerStep(flow, signIn, onBack = { back() })
        Step.Create -> CreateStep(flow)
        Step.Kit -> KitStep(flow)
        Step.Biometrics -> BiometricsStep(flow, done)
        Step.Username -> UsernameStep(flow)
        Step.ShowCode -> ShowCodeStep(flow)
        Step.SecretKey -> SecretKeyStep(flow)
        Step.Password -> PasswordStep(flow)
        Step.Scan -> Screen(t("Scan a sign-in code"), onBack = { flow.back() }, close = true) { m ->
            Column(m) {
                Scanner(t("Scan the code on your Emergency Kit, or on a signed-in device under Settings → Add a device.")) { code ->
                    if (isPairingCode(code)) return@Scanner t("That's the code a new device shows. Scan it from a device that's already signed in, under Settings → your account → Add a device.")
                    val d = parseDeviceCode(code) ?: return@Scanner t("That isn't a Plaintext sign-in code.")
                    val address = runCatching { serverAddress(d.server) }.getOrElse { return@Scanner errorText(it) }
                    flow.server = address.url
                    flow.username = d.username
                    flow.secretKey = d.secretKey
                    flow.back()
                    flow.go(Step.Password)
                    null
                }
            }
        }
    }
}

@Composable
private fun Welcome(adding: Boolean, onClose: (() -> Unit)?, flow: Flow) {
    Column(
        Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (onClose != null) Row(Modifier.fillMaxWidth()) { TextButton(onClick = onClose) { Text(t("Cancel")) } }
        Spacer(Modifier.weight(1f))
        Icon(Icons.Rounded.Shield, null, tint = P.accent, modifier = Modifier.size(48.dp))
        Spacer(Modifier.height(16.dp))
        Wordmark(40.sp)
        Spacer(Modifier.height(16.dp))
        Text(
            if (adding) t("Add an account on any server: your family’s, your work’s, or Plaintext Cloud.")
            else t("Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext."),
            style = MaterialTheme.typography.titleMedium, color = P.muted, textAlign = TextAlign.Center,
            modifier = Modifier.widthIn(max = 420.dp),
        )
        Spacer(Modifier.weight(1f))
        Column(Modifier.widthIn(max = 420.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            PrimaryButton(t("Create account"), { flow.create = true; flow.go(Step.Server) })
            SecondaryButton(t("Sign in"), { flow.create = false; flow.go(Step.Server) })
        }
        if (!adding) FeedbackLink()
    }
}

@Composable
private fun ServerStep(flow: Flow, signIn: Boolean, onBack: () -> Unit) {
    val model = LocalContext.current.model
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // Bumped by each check and by Cancel: a check given up on still runs to its timeout in Rust, and its answer is ignored.
    var attempt by remember { mutableStateOf(0) }
    var host by remember { mutableStateOf("") }
    var slow by remember { mutableStateOf(false) }
    LaunchedEffect(busy) { slow = false; if (busy) { delay(8_000); slow = true } }
    val cloud = cloudServer()
    val recents = model.vault.recentServers.filter { it != cloud }
    val insecure = !flow.useCloud && runCatching { serverAddress(flow.custom).insecure }.getOrDefault(false)

    // Continue and Return sign in on the lock screen's sign-in; its secondary button creates.
    fun next(create: Boolean = !signIn && flow.create) {
        if (busy) return
        flow.create = create
        error = null
        val address = runCatching { serverAddress(if (flow.useCloud) cloud else flow.custom) }.getOrElse { error = errorText(it); return }
        val a = ++attempt
        host = address.url.substringAfter("://")
        busy = true
        scope.launch {
            try {
                val info = model.call { serverInfo(address.url) }
                if (a != attempt) return@launch
                flow.server = address.url
                flow.info = info
                // Not from the lock screen: a server offered later to the owner is theirs to pick (see [Model.unconfirmed]).
                if (!model.restricted) model.vault.recentServers = listOf(address.url) + model.vault.recentServers.filter { it != address.url }
                if (flow.path.lastOrNull() == Step.Server) flow.go(if (flow.create) Step.Create else Step.Username)
            } catch (e: Exception) {
                if (a == attempt) error = setupError(e, typedAddress = !flow.useCloud)
            } finally {
                if (a == attempt) busy = false
            }
        }
    }

    val ready = flow.useCloud || flow.custom.isNotBlank()
    StepPage(
        if (signIn) t("Sign in to your account") else t("Where are your vaults?"),
        if (signIn) t("Start with the server your account is on. Your Emergency Kit names it.")
        else t("Pick the server that keeps your encrypted vaults. You can add accounts on other servers later."),
        onBack = onBack,
        actions = {
            PrimaryButton(t("Continue"), { next() }, enabled = ready, busy = busy)
            if (signIn) TextButton(onClick = { next(create = true) }, enabled = ready && !busy, modifier = Modifier.align(Alignment.CenterHorizontally)) {
                Text(t("Create a new account instead"))
            }
            if (busy && slow) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(t("Still connecting to {server}…", "server" to host), color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                TextButton(onClick = { attempt++; busy = false }) { Text(t("Stop waiting")) }
            }
        },
    ) {
        Choice(flow.useCloud, t("Plaintext Cloud"), t("We run the server, so there’s nothing to set up. Your vaults reach it already encrypted, and neither we nor anyone who breaks in can read them."), Icons.Rounded.Cloud) { flow.useCloud = true }
        Choice(!flow.useCloud, t("My own server"), t("The Plaintext server you or your family run. Your vaults reach it already encrypted too, so nobody who breaks in can read them."), Icons.Rounded.Dns) { flow.useCloud = false }
        if (!flow.useCloud) {
            Field(
                t("Server address"), flow.custom, { flow.custom = it }, kind = Input.Url, placeholder = t("vault.example.com"),
                note = t("A domain, an IP address or a Tailscale name, with a port if it needs one."), onDone = { next() },
            )
            if (insecure) Note(t("Without https, anyone on your network can see which server you use."))
            if (recents.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(t("Recent"), color = P.muted, style = MaterialTheme.typography.labelLarge)
                    recents.forEach { r ->
                        Row(
                            Modifier.fillMaxWidth().clickable { flow.custom = r }.padding(vertical = 10.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(Icons.Rounded.History, null, tint = P.accent, modifier = Modifier.size(18.dp))
                            Text(r, color = P.accent, fontFamily = Mono, style = MaterialTheme.typography.bodyMedium.copy(textDirection = TextDirection.ContentOrLtr))
                        }
                    }
                }
            }
        }
        ErrorNote(error)
    }
}

@Composable
private fun Choice(selected: Boolean, title: String, detail: String, icon: androidx.compose.ui.graphics.vector.ImageVector, onClick: () -> Unit) {
    Card(Modifier.semantics { this.selected = selected }.clickable(role = Role.RadioButton, onClick = onClick), selected = selected) {
        Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            Icon(icon, null, tint = P.accent, modifier = Modifier.size(28.dp))
            Column(Modifier.weight(1f)) {
                Text(title, fontWeight = FontWeight.SemiBold, color = P.fg)
                Text(detail, color = P.muted, style = MaterialTheme.typography.bodyMedium)
            }
            Icon(if (selected) Icons.Rounded.CheckCircle else Icons.Rounded.RadioButtonUnchecked, null, tint = if (selected) P.accent else P.line)
        }
    }
}

@Composable
private fun CreateStep(flow: Flow) {
    val model = LocalContext.current.model
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // The account may already exist once the server answers: stay until it does.
    BackHandler(enabled = busy) {}
    var reveal by remember { mutableStateOf(false) }
    val first = flow.info?.first == true
    val needsInvite = flow.info?.open == false && !first
    val setup = flow.info?.setup == true
    val ready = validUsername(flow.username.lowercase()) && passwordStrength(flow.password).level >= 1u &&
        (!needsInvite || setup || flow.invite.isNotBlank()) && (!setup || flow.invite.isNotBlank())

    fun create() {
        error = null
        busy = true
        val (server, username, password, invite) = listOf(flow.server, flow.username.lowercase().trim(), flow.password, if (first && !setup) "" else flow.invite.trim()) // a fresh server has no inviters
        scope.launch {
            try {
                val r = model.addAccount({ it.signup(server, username, password, invite.ifEmpty { null }) }) { Triple(it.account, it.secretKey, it.unlock) }
                flow.signup = r
                // Best effort, with the password still at hand: signup has succeeded either way,
                // and the kit shows meanwhile. In the model's scope, so leaving the step doesn't cut it short.
                if (r.unlock == null) {
                    flow.accountLogin = Result.failure(UserError("Not signed in"))
                } else {
                    model.scope.launch {
                        val res = runCatching {
                            model.call {
                                val kit = runCatching { EmergencyKit.pdf(r.secretKey, r.account.server, r.account.username) }.getOrNull()
                                it.saveAccountLogin(r.account.id, password, r.secretKey, kit)
                            }
                        }
                        // Locked mid-save: it may have been pushed, so say nothing rather than "couldn't".
                        if (res.exceptionOrNull() is PlaintextException.Locked) return@launch
                        flow.accountLogin = res
                        // Past the kit step already: its note isn't there to say so (and nothing over the lock screen).
                        if (res.isFailure && !model.locked && flow.path.lastOrNull() != Step.Kit) model.say(t("Plaintext couldn't save a login for this account in your Account vault. You can add it yourself."))
                    }
                }
                flow.password = ""
                flow.go(Step.Kit)
            } catch (e: Exception) {
                error = setupError(e)
            } finally {
                busy = false
            }
        }
    }

    StepPage(
        t("Create your account"), t("on {server}", "server" to flow.server.substringAfter("://")), onBack = if (busy) null else ({ flow.back() }),
        actions = { PrimaryButton(t("Create account"), ::create, enabled = ready, busy = busy) },
    ) {
        Field(
            t("Username"), flow.username, { flow.username = it.lowercase() }, kind = Input.Username, placeholder = t("alex"),
            note = t("Lowercase letters, digits, dots, dashes or underscores. People share vaults with you by this name."),
        )
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Field(t("Password"), flow.password, { flow.password = it }, kind = Input.Password, placeholder = t("A long, memorable password"), revealed = reveal,
                trailing = {
                    Row {
                        IconButton(onClick = { reveal = !reveal }) {
                            Icon(if (reveal) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (reveal) t("Hide password") else t("Show password"), tint = P.muted)
                        }
                        GenerateOne(GenScope.Account) { flow.password = it; reveal = true }
                    }
                })
            StrengthMeter(flow.password)
            Text(t("Not sure? The wand next to the eye suggests one that’s easy to remember."), color = P.muted, style = MaterialTheme.typography.bodySmall)
        }
        if (setup) {
            Field(t("Setup code"), flow.invite, { flow.invite = it }, mono = true, note = t("The code the person who runs this server set, so nobody else can claim it first."))
        } else if (needsInvite) {
            Field(t("Invite code"), flow.invite, { flow.invite = it }, mono = true, placeholder = t("Paste the invite code"), note = t("From the person who invited you. It also confirms who they are."))
        }
        if (first) Note(t("Nobody has an account on this server yet, so yours becomes its admin."), P.muted)
        ErrorNote(error)
    }
}

@Composable
private fun KitStep(flow: Flow) {
    val context = LocalContext.current
    val r = flow.signup ?: return
    var saved by remember { mutableStateOf(false) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/pdf")) { uri ->
        if (uri != null) {
            context.model.scope.launch {
                runCatching { EmergencyKit.save(context, uri, r.secretKey, r.account.server, r.account.username) }
                    .onSuccess { saved = true; context.model.flash(t("Emergency Kit saved")) }
                    .onFailure { context.model.say(t("Couldn't save the Emergency Kit there. Try another place.")) }
            }
        }
    }
    StepPage(
        t("Save your Emergency Kit"),
        t("Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server, so keep this kit somewhere safe."),
        onBack = null,
        actions = {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                SecondaryButton(t("Save as PDF"), {
                    context.model.external = true
                    save.launch("Plaintext Emergency Kit - ${r.account.username}.pdf")
                }, Modifier.weight(1f), icon = Icons.Rounded.Save)
                SecondaryButton(t("Print"), { EmergencyKit.print(context, r.secretKey, r.account.server, r.account.username); saved = true }, Modifier.weight(1f), icon = Icons.Rounded.Print)
            }
            SecondaryButton(t("Copy as text"), {
                context.model.copy(EmergencyKit.text(r.secretKey, r.account.server, r.account.username), t("Emergency Kit"))
                saved = true
            }, Modifier.fillMaxWidth(), icon = Icons.Rounded.ContentCopy)
            PrimaryButton(t("I’ve saved it"), { flow.go(Step.Biometrics) }, enabled = saved)
            if (!saved) Text(t("Save, print or copy the kit first."), color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.align(Alignment.CenterHorizontally))
        },
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(t("Secret Key"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            CodeBlock(
                r.secretKey, style = MaterialTheme.typography.titleLarge.copy(textDirection = TextDirection.ContentOrLtr),
                modifier = Modifier.semantics { contentDescription = t("Secret Key {key}", "key" to r.secretKey.toList().joinToString(" ")) },
            )
        }
        LabeledValue(t("Server"), r.account.server)
        LabeledValue(t("Username"), r.account.username)
        r.warning?.let { Note(it, icon = Icons.Rounded.Warning) }
        flow.accountLogin?.fold(
            { attached -> Note(if (attached) t("Your password and Secret Key are also in a login in your Account vault, with this kit attached. Keep the kit outside the vault too: a copy inside can’t open it.")
                else t("Your password and Secret Key are also in a login in your Account vault, but the kit couldn’t be attached to it. Keep the kit outside the vault too: a copy inside can’t open it."), P.muted) },
            { Note(t("Plaintext couldn’t save a login for this account in your Account vault. Save the kit as usual; you can add the login yourself later."), icon = Icons.Rounded.Warning) },
        )
    }
}

/** The [Model.running] key of finishing onboarding. */
private const val FINISH = "onboarding/finish"

@Composable
private fun BiometricsStep(flow: Flow, done: () -> Unit) {
    val model = LocalContext.current.model
    // Added from the lock screen: it opens with its password, and the setting stays the owner's (see [Model.unconfirmed]).
    val unconfirmed = (flow.signup?.account ?: flow.login?.account)?.id in model.unconfirmed
    val available = Vault.biometricsAvailable(LocalContext.current) && !unconfirmed
    // Not remembered: read again whenever the step recomposes, so a sensor enrolled meanwhile can be named.
    val name = Vault.biometricName(LocalContext.current)
    // Storing the session makes the biometric key the first time, which can take many seconds in StrongBox.
    val busy = FINISH in model.running
    fun finish(on: Boolean) = model.act(FINISH) {
        if (!unconfirmed) model.vault.biometrics = on
        val open = flow.signup?.let { model.added(it.account, it.unlock, it.secretKey) }
            ?: flow.login?.let { model.added(it.account, it.unlock, flow.secretKey) } ?: true
        flow.secretKey = ""
        // Not after a lock meanwhile: it closed this screen, and whatever is open now isn't this one's to close.
        if (open) done()
    }
    StepPage(
        if (unconfirmed) t("Unlock with your password for now") else if (available) t("Unlock with your {name}", "name" to name) else t("Unlock with your fingerprint or face"),
        if (unconfirmed) t("None of the accounts already on this phone was unlocked when you added this one, so it opens with its password until one of them is unlocked alongside it. After that, it opens like the others.")
        else if (available) t("Open Plaintext with your {name} instead of typing your password each time. This doesn't store your password; the keys stay in this phone's secure hardware.", "name" to name)
        else if (Vault.canPrompt(LocalContext.current)) t("Unlocking with a fingerprint or face needs Android 11 or later, so you'll type your password to unlock.")
        else t("This phone has no fingerprint or face unlock set up, so you'll type your password to unlock. You can turn biometric unlock on later in Settings."),
        onBack = null,
        actions = {
            // The spinner only for turning it on: "Not now" just waits briefly, with both buttons off.
            val turningOn = busy && model.vault.biometrics
            if (available) PrimaryButton(t("Turn on biometric unlock"), { finish(true) }, enabled = !busy || turningOn, busy = turningOn)
            SecondaryButton(if (available) t("Not now") else t("Continue"), { finish(false) }, enabled = !busy)
        },
    ) {
        Row(Modifier.fillMaxWidth().padding(vertical = 24.dp), horizontalArrangement = Arrangement.Center) {
            Icon(if (Vault.biometricKind(LocalContext.current) == "face") Icons.Rounded.Face else Icons.Rounded.Fingerprint, null, tint = P.accent, modifier = Modifier.size(80.dp))
        }
    }
}

@Composable
private fun UsernameStep(flow: Flow) {
    StepPage(
        t("Sign in"),
        t("Swap codes with a device that's already signed in, or scan the code on your Emergency Kit.\n\nNo other device with you? Type the Secret Key from your kit. With your password, that's all a new device needs."),
        onBack = { flow.back() },
        actions = {
            PrimaryButton(t("Show a code to scan"), { flow.go(Step.ShowCode) }, icon = Icons.Rounded.QrCode)
            SecondaryButton(t("Scan your Emergency Kit or another device"), { flow.go(Step.Scan) }, icon = Icons.Rounded.QrCodeScanner)
            SecondaryButton(t("Enter Secret Key"), { flow.go(Step.SecretKey) }, enabled = validUsername(flow.username.lowercase()))
        },
    ) {
        Field(t("Username"), flow.username, { flow.username = it.lowercase() }, kind = Input.Username, placeholder = t("alex"))
    }
}

/**
 * The other way round: this phone shows a code, and a signed-in device scans it and sends the username and Secret Key,
 * sealed to this phone (DESIGN "Signing in by showing a code"). Then only the password is left.
 */
@Composable
private fun ShowCodeStep(flow: Flow) {
    val model = LocalContext.current.model
    var code by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    // Bumped by Show a new code: a new mailbox, and leaving the step (or this) cancels the old one's waiting.
    var attempt by remember { mutableStateOf(0) }
    LaunchedEffect(attempt) {
        code = null
        error = null
        val server = flow.server
        try {
            val p = model.call { it.startPairing(server) }
            code = p.code()
            // Each wait gives up after about 20 seconds; one that returns after this step is gone is dropped by call's cancellation.
            while (true) {
                // A dropped connection (a network switch, the phone dozing) waits on the same code; the server says when it expired.
                val d = try { model.call { p.wait() } } catch (_: PlaintextException.Network) { delay(3_000); null } ?: continue
                flow.username = d.username
                flow.secretKey = d.secretKey
                flow.back()
                flow.go(Step.Password)
                return@LaunchedEffect
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            code = null
            error = setupError(e)
        }
    }
    StepPage(
        t("Scan this code with your other device"),
        t("On a phone, tablet or computer that's signed in to this account, open Settings, choose the account, then Add a device → Scan a code on the new device. Your password stays here: you'll type it next."),
        onBack = { flow.back() },
        actions = { if (error != null) PrimaryButton(t("Show a new code"), { attempt++ }) },
    ) {
        Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
            val c = code
            when {
                c != null -> {
                    QrImage(c, 260.dp, t("Sign-in code"))
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                        Text(t("Waiting for your other device…"), color = P.muted)
                    }
                }
                error == null -> CircularProgressIndicator()
            }
        }
        ErrorNote(error)
    }
}

@Composable
private fun SecretKeyStep(flow: Flow) {
    var error by remember { mutableStateOf<String?>(null) }
    fun next() {
        runCatching { normalizeSecretKey(flow.secretKey) }
            .onSuccess { flow.secretKey = it; error = null; flow.go(Step.Password) }
            .onFailure { error = errorText(it) }
    }
    StepPage(
        t("Enter your Secret Key"), t("It's on your Emergency Kit and starts with A1. Dashes and capitals don't matter."), onBack = { flow.back() },
        actions = { PrimaryButton(t("Continue"), ::next, enabled = flow.secretKey.length >= 10) },
    ) {
        Field(t("Secret Key"), flow.secretKey, { flow.secretKey = it }, kind = Input.Secret, placeholder = "A1-XXXXXXX-…", singleLine = false, revealed = true, onDone = ::next)
        ErrorNote(error)
    }
}

@Composable
private fun PasswordStep(flow: Flow) {
    val model = LocalContext.current.model
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // The Secret Key of a sign-in this step left waiting for the account's security key.
    var keySk by remember { mutableStateOf<String?>(null) }
    // The account may already exist once the server answers: stay until it does.
    BackHandler(enabled = busy) {}
    val insecure = runCatching { serverAddress(flow.server).insecure }.getOrDefault(false)
    fun signIn() {
        if (flow.password.isEmpty() || busy) return
        error = null
        busy = true
        val (server, sk, pw) = Triple(flow.server, flow.secretKey, flow.password)
        scope.launch {
            try {
                // Before the server sees the key: see [Model.refuseReplacing].
                model.refuseReplacing(secretKeyAccount(sk), server)
                flow.login = model.addAccount({ it.login(server, sk, pw) }) { Triple(it.account, sk, it.unlock) }
                flow.password = ""
                flow.go(Step.Biometrics)
            } catch (_: PlaintextException.KeyNeeded) {
                flow.password = ""
                keySk = sk
                model.keyPage = model.core.pendingKeyPage()
            } catch (e: Exception) {
                error = setupError(e)
            } finally {
                busy = false
            }
        }
    }
    StepPage(
        t("Enter your password"), accountLabel(flow.server, flow.username), onBack = if (busy) null else ({ flow.back() }),
        actions = { PrimaryButton(t("Sign in"), ::signIn, enabled = flow.password.isNotEmpty(), busy = busy) },
    ) {
        val waiting = keySk
        if (waiting != null && model.keyPage != null) KeyStep { how ->
            val sk = waiting
            flow.login = model.addAccount(how) { Triple(it.account, sk, it.unlock) }
            flow.go(Step.Biometrics)
        } else Field(t("Password"), flow.password, { flow.password = it }, kind = Input.Password, onDone = ::signIn)
        if (insecure) Note(t("Without https, anyone on your network can see which server you use."))
        ErrorNote(error)
    }
}
