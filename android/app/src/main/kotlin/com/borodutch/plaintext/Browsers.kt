package com.borodutch.plaintext

import android.content.Context
import android.content.pm.PackageManager

/**
 * Browsers whose word on a web page we believe (Autofill's web domain, and a passkey request's origin): each
 * by package name and the SHA-256 of a certificate it is signed with, any one of them. Any other app, or one
 * that took a listed name without its key (sideloaded), could claim any site, so it gets the logins saved for
 * the app itself. Only maintained browsers: a discontinued one's package (or a generic Chromium build's) could
 * be published by anyone.
 *
 * Digests come from Google's list for Credential Manager (gstatic.com/gpm-passkeys-privileged-apps/apps.json),
 * except: Tor Browser, IronFox and Iceraven from their release APKs (the latter two as in Bitwarden's community
 * list), and DuckDuckGo's second key from F-Droid's index (F-Droid builds and signs that one).
 */
object Browsers {
    val CERTS: Map<String, List<String>> = mapOf(
        "com.android.chrome" to listOf(
            "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83",
            "19:75:B2:F1:71:77:BC:89:A5:DF:F3:1F:9E:64:A6:CA:E2:81:A5:3D:C1:D1:D5:9B:1D:14:7F:E1:C8:2A:FA:00",
        ),
        "com.chrome.beta" to listOf(
            "DA:63:3D:34:B6:9E:63:AE:21:03:B4:9D:53:CE:05:2F:C5:F7:F3:C5:3A:AB:94:FD:C2:A2:08:BD:FD:14:24:9C",
            "3D:7A:12:23:01:9A:A3:9D:9E:A0:E3:43:6A:B7:C0:89:6B:FB:4F:B6:79:F4:DE:5F:E7:C2:3F:32:6C:8F:99:4A",
        ),
        "com.chrome.dev" to listOf(
            "90:44:EE:5F:EE:4B:BC:5E:21:DD:44:66:54:31:C4:EB:1F:1F:71:A3:27:16:A0:BC:92:7B:CB:B3:92:33:CA:BF",
            "3D:7A:12:23:01:9A:A3:9D:9E:A0:E3:43:6A:B7:C0:89:6B:FB:4F:B6:79:F4:DE:5F:E7:C2:3F:32:6C:8F:99:4A",
        ),
        "com.chrome.canary" to listOf("20:19:DF:A1:FB:23:EF:BF:70:C5:BC:D1:44:3C:5B:EA:B0:4F:3F:2F:F4:36:6E:9A:C1:E3:45:76:39:A2:4C:FC"),
        "app.vanadium.browser" to listOf("C6:AD:B8:B8:3C:6D:4C:17:D2:92:AF:DE:56:FD:48:8A:51:D3:16:FF:8F:2C:11:C5:41:02:23:BF:F8:A7:DB:B3"),
        "com.brave.browser" to listOf("9C:2D:B7:05:13:51:5F:DB:FB:BC:58:5B:3E:DF:3D:71:23:D4:DC:67:C9:4F:FD:30:63:61:C1:D7:9B:BF:18:AC"),
        "com.microsoft.emmx" to listOf("01:E1:99:97:10:A8:2C:27:49:B4:D5:0C:44:5D:C8:5D:67:0B:61:36:08:9D:0A:76:6A:73:82:7C:82:A1:EA:C9"),
        "com.sec.android.app.sbrowser" to listOf(
            "34:DF:0E:7A:9F:1C:F1:89:2E:45:C0:56:B4:97:3C:D8:1C:CF:14:8A:40:50:D1:1A:EA:4A:C5:A6:5F:90:0A:42",
            "C8:A2:E9:BC:CF:59:7C:2F:B6:DC:66:BE:E2:93:FC:13:F2:FC:47:EC:77:BC:6B:2B:0D:52:C1:1F:51:19:2A:B8",
        ),
        "com.duckduckgo.mobile.android" to listOf(
            "BB:7B:B3:1C:57:3C:46:A1:DA:7F:C5:C5:28:A6:AC:F4:32:10:84:56:FE:EC:50:81:0C:7F:33:69:4E:B3:D2:D4",
            "F0:70:7D:02:1C:0B:F3:E6:F8:DC:C1:1B:A3:F5:70:04:25:D5:97:DC:A3:01:A3:1E:21:05:56:93:4E:BB:1B:0A",
        ),
        "com.opera.browser" to listOf("5D:6A:FB:F8:7F:65:2A:F0:46:47:AD:A0:DF:63:4C:F2:23:70:90:0B:16:4B:09:D5:0B:D2:3A:A2:CB:52:85:B8"),
        "com.vivaldi.browser" to listOf("E8:A7:85:44:65:5B:A8:C0:98:17:F7:32:76:8F:56:89:B1:66:2E:C4:B2:BC:5A:0B:C0:EC:13:8D:33:CA:3D:1E"),
        "org.mozilla.firefox" to listOf("A7:8B:62:A5:16:5B:44:94:B2:FE:AD:9E:76:A2:80:D2:2D:93:7F:EE:62:51:AE:CE:59:94:46:B2:EA:31:9B:04"),
        "org.mozilla.firefox_beta" to listOf("A7:8B:62:A5:16:5B:44:94:B2:FE:AD:9E:76:A2:80:D2:2D:93:7F:EE:62:51:AE:CE:59:94:46:B2:EA:31:9B:04"),
        "org.mozilla.fenix" to listOf("50:04:77:90:88:E7:F9:88:D5:BC:5C:C5:F8:79:8F:EB:F4:F8:CD:08:4A:1B:2A:46:EF:D4:C8:EE:4A:EA:F2:11"),
        "org.mozilla.focus" to listOf("62:03:A4:73:BE:36:D6:4E:E3:7F:87:FA:50:0E:DB:C7:9E:AB:93:06:10:AB:9B:9F:A4:CA:7D:5C:1F:1B:4F:FC"),
        "org.mozilla.klar" to listOf("62:03:A4:73:BE:36:D6:4E:E3:7F:87:FA:50:0E:DB:C7:9E:AB:93:06:10:AB:9B:9F:A4:CA:7D:5C:1F:1B:4F:FC"),
        "org.torproject.torbrowser" to listOf("20:06:1F:04:5E:73:7C:67:37:5C:17:79:4C:FE:DB:43:6A:03:CE:C6:BA:CB:7C:B9:F9:66:42:20:5C:A2:CE:C8"),
        "org.ironfoxoss.ironfox" to listOf("C5:E2:91:B5:A5:71:F9:C8:CD:9A:97:99:C2:C9:4E:02:EC:97:03:94:88:93:F2:CA:75:6D:67:B9:42:04:F9:04"),
        "io.github.forkmaintainers.iceraven" to listOf("9C:0D:22:37:9F:48:7B:70:A4:F9:F8:BE:C0:17:3C:F9:1A:16:44:F0:8F:93:38:5B:5B:78:2C:E3:76:60:BA:81"),
    )

    /** [CERTS] as Credential Manager's list of privileged apps, for `CallingAppInfo.getOrigin`. */
    val allowlist: String by lazy {
        CERTS.entries.joinToString(",", """{"apps":[""", "]}") { (pkg, certs) ->
            val signatures = certs.joinToString(",") { """{"build":"release","cert_fingerprint_sha256":"$it"}""" }
            """{"type":"android","info":{"package_name":"$pkg","signatures":[$signatures]}}"""
        }
    }

    internal fun bytes(digest: String) = digest.split(':').map { it.toInt(16).toByte() }.toByteArray()

    /** Whether [pkg] is a listed browser signed with its key. A certificate it rotated away from still counts, as Android counts it. */
    fun trusted(context: Context, pkg: String): Boolean = CERTS[pkg].orEmpty().any {
        context.packageManager.hasSigningCertificate(pkg, bytes(it), PackageManager.CERT_INPUT_SHA256)
    }
}
