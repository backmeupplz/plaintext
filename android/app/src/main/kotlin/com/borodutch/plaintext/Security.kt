package com.borodutch.plaintext

import android.app.AlarmManager
import android.app.KeyguardManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.content.res.Resources
import android.os.Build
import android.os.PersistableBundle
import android.os.SystemClock
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.UserNotAuthenticatedException
import android.util.Base64
import android.util.Log
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import org.json.JSONArray
import org.json.JSONObject
import uniffi.plaintext_ffi.UnlockData
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.SecureRandom
import java.security.spec.MGF1ParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.concurrent.ConcurrentHashMap
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.OAEPParameterSpec
import javax.crypto.spec.PSource
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The biometric key itself failed to decrypt, after a good check and while still valid. */
class BioKeyException(cause: Exception) : Exception(cause)

/** An account this device knows, signed in or not. */
data class KnownAccount(val id: String, val server: String, val username: String) {
    /** `vault.example.com:8443` for `https://vault.example.com:8443`. */
    val host: String get() = server.substringAfter("://")
    val name: String get() = "$username@$host"
}

/**
 * What this device keeps, in its no-backup folder (backups and device transfers are off in the manifest too):
 * - the known accounts (id, server, username), in the clear;
 * - each account's Secret Key, sealed by a Keystore AES key that needs no authentication (like the iOS
 *   keychain's "after first unlock"), so the password alone unlocks on this device;
 * - each account's session token and Account Key, sealed to a Keystore RSA key whose private half only
 *   works for a few seconds after a strong biometric check and dies when a new fingerprint or face is
 *   enrolled. With [Vault.screenLock] on, the phone's PIN, pattern or password opens it too, so it outlives an
 *   enrolment (whoever knows those can enrol a finger) and dies with the screen lock. Sealing needs only the public half, so saving a session never prompts; one prompt opens
 *   every account. That's sealed again under the device key: RSA is classical, so a copy of the storage
 *   alone mustn't open it to a quantum computer. The password itself is never stored.
 */
class Vault(private val context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences("plaintext", Context.MODE_PRIVATE)
    private val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    var known: List<KnownAccount>
        get() = runCatching {
            val a = JSONArray(prefs.getString("accounts", "[]"))
            (0 until a.length()).map { a.getJSONObject(it).let { o -> KnownAccount(o.getString("id"), o.getString("server"), o.getString("username")) } }
        }.getOrDefault(emptyList())
        set(v) {
            val a = JSONArray()
            v.forEach { a.put(JSONObject().put("id", it.id).put("server", it.server).put("username", it.username)) }
            prefs.edit().putString("accounts", a.toString()).apply()
        }

    // ----- Settings -----
    /** 0: as soon as Plaintext is left; [ON_DEVICE_LOCK]: no idle time, only when the screen turns off. */
    var autoLockMinutes: Int
        get() = prefs.getInt("autoLockMinutes", 10)
        set(v) = prefs.edit().putInt("autoLockMinutes", v).apply()
    var clipboardSeconds: Int
        get() = prefs.getInt("clipboardSeconds", 90)
        set(v) = prefs.edit().putInt("clipboardSeconds", v).apply()
    /** Copying an item's value sends the app to the back ([Model.copyValue]). */
    var minimizeAfterCopy: Boolean
        get() = prefs.getBoolean("minimizeAfterCopy", false)
        set(v) = prefs.edit().putBoolean("minimizeAfterCopy", v).apply()
    var biometrics: Boolean
        get() = prefs.getBoolean("biometrics", true)
        set(v) = prefs.edit().putBoolean("biometrics", v).apply()
    /** The phone's own screen lock (PIN, pattern or password) unlocks too. Off unless turned on. */
    var screenLock: Boolean
        get() = prefs.getBoolean("screenLock", false)
        set(v) = prefs.edit().putBoolean("screenLock", v).apply()
    /** What a prompt that opens the stored sessions takes now, as [BiometricManager] flags: 0 when only the password unlocks. */
    val unlockWith: Int
        get() = (if (biometrics && biometricsAvailable(context)) BIOMETRIC_STRONG else 0) or (if (screenLock && screenLockAvailable(context)) DEVICE_CREDENTIAL else 0)
    var linkPage: String
        get() = prefs.getString("linkPage", null) ?: ""
        set(v) = prefs.edit().putString("linkPage", v).apply()
    var breachCheck: Boolean
        get() = prefs.getBoolean("breachCheck", false)
        set(v) = prefs.edit().putBoolean("breachCheck", v).apply()
    /** The vault menu's Categories are open, listing each kind of item. */
    var categoriesOpen: Boolean
        get() = prefs.getBoolean("categoriesOpen", false)
        set(v) = prefs.edit().putBoolean("categoriesOpen", v).apply()
    /** The accounts folded in the vault menu, by id, and whether its Tags are: open at first. */
    var accountsFolded: Set<String>
        get() = prefs.getStringSet("accountsFolded", null).orEmpty()
        set(v) = prefs.edit().putStringSet("accountsFolded", v).apply()
    var tagsFolded: Boolean
        get() = prefs.getBoolean("tagsFolded", false)
        set(v) = prefs.edit().putBoolean("tagsFolded", v).apply()
    var sortRecent: Boolean
        get() = prefs.getBoolean("sortRecent", false)
        set(v) = prefs.edit().putBoolean("sortRecent", v).apply()
    /** A new login starts with "Fill only on this subdomain" on. */
    var newExact: Boolean
        get() = prefs.getBoolean("newExact", true)
        set(v) = prefs.edit().putBoolean("newExact", v).apply()
    /** Settings' "Website icons": each site's own icon, asked from that site (DESIGN.md "Website icons"). */
    var siteIcons: Boolean
        get() = prefs.getBoolean("siteIcons", true)
        set(v) = prefs.edit().putBoolean("siteIcons", v).apply()
    /** Logins as chips in the keyboard (Android 11+), not the dropdown: off for a keyboard that asks for them and hides them. */
    var inlineAutofill: Boolean
        get() = prefs.getBoolean("inlineAutofill", true)
        set(v) = prefs.edit().putBoolean("inlineAutofill", v).apply()
    /**
     * The kinds (`card`, `identity`) saved when Plaintext last locked (or Autofill last looked, unlocked), so a locked
     * Plaintext offers to unlock only on a form it may fill; null until then.
     */
    var autofillKinds: Set<String>?
        get() = prefs.getStringSet("autofillKinds", null)?.toSet()
        set(v) = prefs.edit().putStringSet("autofillKinds", v).apply()
    /** See [Model.unconfirmed]. */
    var unconfirmed: Set<String>
        get() = prefs.getStringSet("unconfirmed", null)?.toSet() ?: emptySet()
        set(v) = prefs.edit().putStringSet("unconfirmed", v).apply()
    var recentServers: List<String>
        get() = prefs.getString("recentServers", "")!!.split("\n").filter { it.isNotBlank() }
        set(v) = prefs.edit().putString("recentServers", v.take(5).joinToString("\n")).apply()

    // ----- Secret Keys (device key, no authentication) -----

    /**
     * Secret Keys this phone couldn't store (a Keystore error): kept until the app is closed, so a lock before the
     * Emergency Kit is saved doesn't lose the account. Stored and read off the main thread too.
     */
    private val unstored = ConcurrentHashMap<String, String>()

    fun saveSecretKey(account: String, sk: String) {
        try {
            prefs.edit().putString("sk.$account", seal(deviceKey(), sk.toByteArray())).apply()
        } catch (x: Throwable) {
            unstored[account] = sk
            throw x
        }
        unstored.remove(account)
    }

    fun secretKey(account: String): String? = runCatching {
        prefs.getString("sk.$account", null)?.let { String(open(deviceKey(), it)) }
    }.getOrNull() ?: unstored[account]

    /** Only in memory: it's gone once the app is closed. */
    fun secretKeyUnstored(account: String) = unstored.containsKey(account)

    // ----- Sessions (biometric key) -----

    fun hasSession(account: String) = prefs.contains("$SESSION$account") || prefs.contains("$LEGACY$account")
    fun anySession() = known.any { hasSession(it.id) }

    /** Seal a session to the biometric key's public half: no prompt, but making the key can take seconds, so not on the main thread. */
    fun saveSession(account: String, u: UnlockData) {
        val body = JSONObject()
            .put("token", u.token)
            .put("accountId", b64(u.accountId))
            .put("accountKey", b64(u.accountKey))
            .toString().toByteArray()
        val dataKey = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val rsa = Cipher.getInstance(RSA).apply { init(Cipher.ENCRYPT_MODE, bioPublic(), OAEP) }
        val wrapped = rsa.doFinal(dataKey)
        val sealed = seal(SecretKeySpec(dataKey, "AES"), body)
        dataKey.fill(0)
        body.fill(0)
        prefs.edit().putString("$SESSION$account", seal(deviceKey(), (b64(wrapped) + "." + sealed).toByteArray())).remove("$LEGACY$account").apply()
    }

    /** Sessions as 0.1.5 and earlier stored them (RSA only) get the device key's seal too: no prompt needed. */
    fun upgradeSessions() = known.forEach { k ->
        val old = prefs.getString("$LEGACY${k.id}", null) ?: return@forEach
        // A failure drops it rather than keep it sealed under RSA alone: the password unlocks once, and stores it afresh.
        runCatching { prefs.edit().putString("$SESSION${k.id}", seal(deviceKey(), old.toByteArray())).remove("$LEGACY${k.id}").apply() }
            .onFailure { Log.w("Plaintext", "Couldn't add the device seal to a stored session: ${it.javaClass.simpleName}"); forgetSession(k.id) }
    }

    /**
     * Open stored sessions. Call within a few seconds of a successful BiometricPrompt. Throws
     * [android.security.keystore.KeyPermanentlyInvalidatedException] when biometrics changed since.
     */
    fun sessions(): Map<String, UnlockData> = known.mapNotNull { k -> session(k.id)?.let { k.id to it } }.toMap()

    /** One stored session, under the same rules as [sessions]. */
    fun session(account: String): UnlockData? {
        val raw = prefs.getString("$SESSION$account", null)?.let { outer ->
            try {
                String(open(deviceKey(), outer))
            } catch (e: Exception) {
                // Another device key (the old one is gone) or a damaged value never opens: that session goes. Any
                // other Keystore error may pass: thrown as itself, never as the biometric key's invalidation.
                if (e !is AEADBadTagException && e !is IllegalArgumentException && e !is IndexOutOfBoundsException) throw IllegalStateException("the device seal", e)
                Log.w("Plaintext", "A stored session's device seal didn't open")
                forgetSession(account)
                return null
            }
        } ?: return null
        val key = ks.getKey(BIO, null) as? java.security.PrivateKey
            ?: return null.also { Log.w("Plaintext", "A stored session's biometric key is gone") }
        val (wrapped, sealed) = raw.split(".", limit = 2).let { unb64(it[0]) to it[1] }
        val dataKey = try {
            Cipher.getInstance(RSA).apply { init(Cipher.DECRYPT_MODE, key, OAEP) }.doFinal(wrapped)
        } catch (e: UserNotAuthenticatedException) {
            throw e
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw e
        } catch (e: Exception) {
            throw BioKeyException(e)
        }
        val body = open(SecretKeySpec(dataKey, "AES"), sealed)
        dataKey.fill(0)
        val o = JSONObject(String(body))
        body.fill(0)
        return UnlockData(o.getString("token"), unb64(o.getString("accountId")), unb64(o.getString("accountKey")))
    }

    fun forgetSession(account: String) = prefs.edit().remove("$SESSION$account").remove("$LEGACY$account").apply()

    /** Biometrics changed or were turned off: every stored session goes, and so does the key. */
    fun forgetAllSessions() {
        prefs.edit().apply { known.forEach { remove("$SESSION${it.id}"); remove("$LEGACY${it.id}") } }.apply()
        runCatching { ks.deleteEntry(BIO) }
    }

    fun forget(account: String) {
        unstored.remove(account)
        accountsFolded -= account
        prefs.edit().remove("$SESSION$account").remove("$LEGACY$account").remove("sk.$account").remove("sessionIds.$account").apply()
    }

    /**
     * This phone's sessions of the account that still need ending ([Model] `endReplaced`), newest (the current one)
     * last. Ids aren't secret, and backups are off, so they stay on this phone.
     */
    fun sessionIds(account: String) = prefs.getString("sessionIds.$account", "")!!.split(",").filter { it.isNotEmpty() }
    fun saveSessionIds(account: String, ids: List<String>) = prefs.edit().putString("sessionIds.$account", ids.joinToString(",")).apply()

    // ----- Keys -----

    private fun deviceKey(): SecretKey {
        (ks.getKey(DEVICE, null) as? SecretKey)?.let { return it }
        // A Secret Key that fails to seal right after signup would be lost, so a StrongBox key must work once first.
        val probe = { k: SecretKey -> check(open(k, seal(k, PROBE)).contentEquals(PROBE)) }
        return strongBoxOrNot(DEVICE, probe = probe) { strong ->
            KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
                init(
                    KeyGenParameterSpec.Builder(DEVICE, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setKeySize(256)
                        .setIsStrongBoxBacked(strong)
                        .build(),
                )
            }.generateKey()
        }
    }

    /** The biometric key's public half, as a plain key so encrypting happens in software. */
    private fun bioPublic(): java.security.PublicKey {
        // Invalidated by a new enrolment: sessions sealed to it could never open, so start over with a new key.
        // biometricsAvailable() keeps every caller on Android 11 or later.
        if (Build.VERSION.SDK_INT < 30) throw IllegalStateException("biometric unlock needs Android 11")
        if (ks.containsAlias(BIO) && !bioKeyUsable()) forgetAllSessions()
        val cert = ks.getCertificate(BIO) ?: run {
            // Decrypting needs a fingerprint, so a StrongBox key can't be tried here: bioKeyFailed() moves it to the TEE.
            strongBoxOrNot(BIO, allowed = !prefs.getBoolean("bioTee", false)) { strong ->
                prefs.edit().putBoolean("bioStrongBox", strong).apply()
                KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_RSA, "AndroidKeyStore").apply {
                    val b = KeyGenParameterSpec.Builder(BIO, KeyProperties.PURPOSE_DECRYPT)
                        .setKeySize(2048)
                        // OAEP's digest; StrongBox only has to support SHA-256. MGF1 uses SHA-1, the platform default
                        // (Android 14+ tags it on the key by itself).
                        .setDigests(KeyProperties.DIGEST_SHA256)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_RSA_OAEP)
                        .setUserAuthenticationRequired(true)
                        .setInvalidatedByBiometricEnrollment(!screenLock)
                        .setIsStrongBoxBacked(strong)
                    // As the settings are, not what's enrolled now: a finger enrolled later opens it too.
                    b.setUserAuthenticationParameters(
                        AUTH_SECONDS,
                        (if (biometrics || !screenLock) KeyProperties.AUTH_BIOMETRIC_STRONG else 0) or (if (screenLock) KeyProperties.AUTH_DEVICE_CREDENTIAL else 0),
                    )
                    initialize(b.build())
                }.generateKeyPair()
            }
            ks.getCertificate(BIO)
        }
        return KeyFactory.getInstance("RSA").generatePublic(X509EncodedKeySpec(cert.publicKey.encoded))
    }

    private fun bioKeyUsable() = try {
        Cipher.getInstance(RSA).init(Cipher.DECRYPT_MODE, ks.getKey(BIO, null) as java.security.PrivateKey, OAEP)
        true
    } catch (_: KeyPermanentlyInvalidatedException) {
        false
    } catch (_: Exception) {
        true // not authenticated right now, which is fine for sealing
    }

    /**
     * StrongBox when the phone has one, the TEE when StrongBox is busy, turns the key spec down or the new key fails
     * [probe]. A real problem still surfaces from the TEE attempt.
     */
    private fun <T> strongBoxOrNot(alias: String, allowed: Boolean = true, probe: (T) -> Unit = {}, make: (Boolean) -> T): T {
        val start = System.currentTimeMillis()
        if (allowed && context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)) {
            try {
                return make(true).also(probe).also { Log.i("Plaintext", "Made $alias in StrongBox in ${System.currentTimeMillis() - start} ms") }
            } catch (e: Exception) {
                Log.w("Plaintext", "StrongBox refused $alias after ${System.currentTimeMillis() - start} ms, using the TEE: ${e.javaClass.simpleName}")
                runCatching { ks.deleteEntry(alias) }
            }
        }
        val tee = System.currentTimeMillis()
        return make(false).also { Log.i("Plaintext", "Made $alias in the TEE in ${System.currentTimeMillis() - tee} ms") }
    }

    /**
     * A biometric check passed but the key couldn't decrypt. A StrongBox key that fails this way would fail every
     * time, so drop it and its sessions, and make the next one in the TEE. Returns whether it did.
     */
    fun bioKeyFailed(): Boolean {
        if (!prefs.getBoolean("bioStrongBox", false)) return false
        prefs.edit().putBoolean("bioTee", true).putBoolean("bioStrongBox", false).apply()
        forgetAllSessions()
        return true
    }

    private fun seal(key: SecretKey, data: ByteArray): String {
        val c = Cipher.getInstance(AES)
        if (key is SecretKeySpec) {
            val iv = ByteArray(12).also { SecureRandom().nextBytes(it) }
            c.init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(128, iv))
        } else {
            c.init(Cipher.ENCRYPT_MODE, key) // the Keystore picks the IV
        }
        return b64(c.iv) + ":" + b64(c.doFinal(data))
    }

    private fun open(key: SecretKey, s: String): ByteArray {
        val (iv, ct) = s.split(":", limit = 2)
        val c = Cipher.getInstance(AES)
        c.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, unb64(iv)))
        return c.doFinal(unb64(ct))
    }

    companion object {
        const val ON_DEVICE_LOCK = -1
        private const val DEVICE = "plaintext.device"
        private const val BIO = "plaintext.biometric"
        /** Prefs keys of a stored session: sealed under the device key too, and as 0.1.5 and earlier kept it. */
        private const val SESSION = "session2."
        private const val LEGACY = "session."
        private const val AUTH_SECONDS = 15
        private const val AES = "AES/GCM/NoPadding"
        private val PROBE = "plaintext".toByteArray()
        private const val RSA = "RSA/ECB/OAEPWithSHA-256AndMGF1Padding"
        private val OAEP = OAEPParameterSpec("SHA-256", "MGF1", MGF1ParameterSpec.SHA1, PSource.PSpecified.DEFAULT)
        private fun b64(b: ByteArray) = Base64.encodeToString(b, Base64.NO_WRAP)
        private fun unb64(s: String) = Base64.decode(s, Base64.NO_WRAP)

        /**
         * A strong fingerprint or face sensor with something enrolled, on Android 11 or later. Before that, a key usable for
         * a few seconds after authenticating also opens with the screen lock PIN and survives a new enrolment.
         */
        fun biometricsAvailable(context: Context) = Build.VERSION.SDK_INT >= 30 && canPrompt(context)

        /** The phone has a PIN, pattern or password, and a Keystore key can ask for it (Android 11 or later). */
        fun screenLockAvailable(context: Context) = Build.VERSION.SDK_INT >= 30 && context.getSystemService(KeyguardManager::class.java).isDeviceSecure

        /** A strong biometric prompt works (on any version): enough for a fresh check before showing a secret. */
        fun canPrompt(context: Context) =
            BiometricManager.from(context).canAuthenticate(BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS

        /**
         * What unlocks, for the copy: "fingerprint", "face" or "fingerprint or face", in the app's language (lowercase, to go
         * inside a sentence: "Unlock with {name}"). Android 12+ names exactly what the
         * strong prompt takes (not a weak face sensor, nor one with nothing enrolled), but as a label in the phone's
         * language: it's matched against the platform's own labels, so the copy stays in one language. Otherwise (and
         * when both work) it's read from the phone's sensors.
         */
        fun biometricName(context: Context): String = when (biometricKind(context)) {
            "face" -> t("face")
            "fingerprint or face" -> t("fingerprint or face")
            else -> t("fingerprint")
        }

        /** [biometricName] untranslated, to tell them apart: "fingerprint", "face" or "fingerprint or face". */
        fun biometricKind(context: Context): String {
            val pm = context.packageManager
            val face = pm.hasSystemFeature(PackageManager.FEATURE_FACE)
            val sensors = when {
                face && pm.hasSystemFeature(PackageManager.FEATURE_FINGERPRINT) -> "fingerprint or face"
                face -> "face"
                else -> "fingerprint"
            }
            // (With nothing usable, the label names any sensor.)
            if (Build.VERSION.SDK_INT < 31 || !canPrompt(context)) return sensors
            val label = runCatching {
                context.getSystemService(android.hardware.biometrics.BiometricManager::class.java)
                    .getStrings(BIOMETRIC_STRONG).buttonLabel?.toString()
            }.getOrNull() ?: return sensors
            @Suppress("DiscouragedApi") // the platform's labels aren't public; a missing one falls back to the sensors
            fun platform(name: String) = Resources.getSystem().run { getIdentifier(name, "string", "android").takeIf { it != 0 }?.let(::getString) }
            return when (label) {
                platform("fingerprint_app_setting_name") -> "fingerprint"
                platform("face_app_setting_name") -> "face"
                else -> sensors
            }
        }

        /** Why biometric unlock is off, for settings and onboarding copy; null when it's available. */
        fun biometricsMissing(context: Context) = when {
            !canPrompt(context) -> t("Set up a fingerprint or face in Android's settings to unlock with it.")
            Build.VERSION.SDK_INT < 30 -> t("Unlocking with a fingerprint or face needs Android 11 or later.")
            else -> null
        }
    }
}

/** Copies marked sensitive (no preview in the clipboard overlay or keyboard), cleared after a while. */
object Clipboard {
    private const val LABEL = "Plaintext"
    /** Null in a new process, which doesn't know what an earlier one copied; 0 when nothing of ours is there. */
    private var clearAt: Long? = null

    fun copy(context: Context, text: String, sensitive: Boolean, seconds: Int, scope: CoroutineScope) {
        val cm = context.getSystemService(ClipboardManager::class.java)
        val clip = ClipData.newPlainText(LABEL, text)
        if (sensitive) {
            clip.description.extras = PersistableBundle().apply {
                putBoolean(if (Build.VERSION.SDK_INT >= 33) ClipDescription.EXTRA_IS_SENSITIVE else "android.content.extra.IS_SENSITIVE", true)
            }
        }
        cm.setPrimaryClip(clip)
        // What's there now isn't the earlier secret: its timer, or a lock, mustn't clear it.
        if (!sensitive) { clearAt = 0L; alarm(context, null) }
        if (!sensitive || seconds <= 0) return
        val at = System.currentTimeMillis() + seconds * 1000L
        clearAt = at
        alarm(context, SystemClock.elapsedRealtime() + seconds * 1000L)
        scope.launch {
            delay(seconds * 1000L)
            if (clearAt == at) clear(context)
        }
    }

    /**
     * Clear the clipboard unless something else was copied since. In the background Android hides what's on
     * the clipboard, and then it's cleared anyway: a stray clear beats a password left behind. [due]: from [alarm],
     * which is still set only while a copy is.
     */
    fun clear(context: Context, due: Boolean = false) {
        if (clearAt == 0L || clearAt == null && !due) return
        clearAt = 0L
        alarm(context, null)
        runCatching {
            val cm = context.getSystemService(ClipboardManager::class.java)
            val label = runCatching { cm.primaryClipDescription?.label }.getOrNull()
            if (label == null || label == LABEL) cm.clearPrimaryClip()
        }
    }

    /**
     * The timer above stands still while Android has Plaintext frozen in the background, or is gone with its process, so
     * the system wakes it to clear at [at] (elapsed realtime; null: not any more). Android may put an alarm off by three
     * quarters of its wait, except one within 10 seconds, and an exact one needs a permission people grant by hand: so
     * one is set to come by then at the latest, and sets the next until it's time. (Battery Saver holds back all but
     * those allowed while idle, and may put off even these by some minutes.)
     */
    fun alarm(context: Context, at: Long?) {
        val intent = Intent(context, ClipboardAlarm::class.java).addFlags(Intent.FLAG_RECEIVER_FOREGROUND).putExtra("at", at ?: 0L)
        val clear = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        val alarms = context.getSystemService(AlarmManager::class.java)
        if (at == null) return alarms.cancel(clear)
        val now = SystemClock.elapsedRealtime()
        alarms.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME, if (at - now > 10_000) now + (at - now) * 4 / 7 else at, clear)
    }
}

class ClipboardAlarm : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val at = intent.getLongExtra("at", 0L)
        if (SystemClock.elapsedRealtime() < at) Clipboard.alarm(context, at) else Clipboard.clear(context, due = true)
    }
}
