package com.borodutch.plaintext

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.icu.text.MeasureFormat
import android.icu.text.NumberFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import android.location.Geocoder
import android.location.LocationManager
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Map
import androidx.compose.material.icons.rounded.MyLocation
import androidx.compose.material.icons.rounded.NearMe
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.core.location.LocationManagerCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import uniffi.plaintext_ffi.locationLink
import uniffi.plaintext_ffi.locationMoved
import uniffi.plaintext_ffi.locationParts
import kotlin.coroutines.resume

/** A position: degrees, and how far off it may be in meters. */
data class Position(val lat: Double, val lon: Double, val accuracy: Double)

/** How asking where this phone is stands. */
enum class Fix { Looking, Denied, Failed, Found }

private val PERMISSIONS = arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)

/** The approximate location alone will do. */
fun mayLocate(c: Context) = PERMISSIONS.any { ContextCompat.checkSelfPermission(c, it) == PackageManager.PERMISSION_GRANTED }

/** Where this phone is, asked now and kept nowhere, or null when it can't tell (location is off, or no provider finds
 *  it). Android's own LocationManager: no Google library, so both flavors have it. */
@SuppressLint("MissingPermission") // a permission taken back meanwhile is caught
suspend fun whereAmI(c: Context): Position? {
    val lm = c.getSystemService(LocationManager::class.java) ?: return null
    // "fused" is Android's own mix of the others (Android 12); each gives up by itself after half a minute.
    for (p in listOf("fused", LocationManager.NETWORK_PROVIDER, LocationManager.GPS_PROVIDER)) {
        val l = runCatching<android.location.Location?> {
            if (!lm.isProviderEnabled(p)) return@runCatching null
            suspendCancellableCoroutine<android.location.Location?> { k ->
                val stop = android.os.CancellationSignal()
                k.invokeOnCancellation { stop.cancel() }
                LocationManagerCompat.getCurrentLocation(lm, p, stop, ContextCompat.getMainExecutor(c)) { if (k.isActive) k.resume(it) }
            }
        }.onFailure { if (it is kotlin.coroutines.cancellation.CancellationException) throw it }.getOrNull() ?: continue
        return Position(l.latitude, l.longitude, l.accuracy.toDouble())
    }
    return null
}

/** Asks for the permission, once something needs it and it isn't given: what's returned runs [then] with the answer. */
@Composable
private fun askLocation(then: (Boolean) -> Unit): () -> Unit {
    val context = LocalContext.current
    val answer by rememberUpdatedState(then)
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { r -> answer(r.values.any { it }) }
    return {
        if (mayLocate(context)) answer(true)
        else {
            context.model.external = true
            ask.launch(PERMISSIONS)
        }
    }
}

private fun openAppSettings(c: Context) {
    runCatching { c.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", c.packageName, null)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

/** Meters as the app's language writes them: "120 m", "1.4 km". */
fun distanceText(meters: Double): String {
    val far = meters >= 1000
    val digits = NumberFormat.getInstance(appLocale()).apply { maximumFractionDigits = if (far) 1 else 0 }
    return MeasureFormat.getInstance(android.icu.util.ULocale.forLocale(appLocale()), MeasureFormat.FormatWidth.SHORT, digits)
        .format(Measure(if (far) meters / 1000 else meters, if (far) MeasureUnit.KILOMETER else MeasureUnit.METER))
}

/** Looks for what's near while Nearby's list is on screen: as it opens, back in the app, and each *Look again*, but not
 *  again for a rotation or a page closed over it. */
@Composable
fun NearbyLook() {
    val model = LocalContext.current.model
    val look = askLocation { if (it) model.lookNearby() else model.nearbyDenied() }
    LaunchedEffect(model.nearTurn) { if (model.nearLooked != model.nearTurn) { model.nearLooked = model.nearTurn; look() } }
}

/** What Nearby says when it has no items to list. */
@Composable
fun NearbyEmpty() {
    val context = LocalContext.current
    val model = context.model
    val again: @Composable () -> Unit = { SecondaryButton(t("Look again"), { model.nearTurn++ }, Modifier.widthIn(max = 280.dp)) }
    when (model.fix) {
        Fix.Denied -> EmptyState(Icons.Rounded.NearMe, t("Plaintext can’t see where you are")) {
            Hint(t("Allow location for Plaintext in this device’s settings, then try again. Nearby uses it only while it’s open, and Plaintext sends it nowhere."))
            Column(Modifier.widthIn(max = 280.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                PrimaryButton(t("Open Settings"), { openAppSettings(context) })
                again()
            }
        }
        Fix.Failed -> EmptyState(Icons.Rounded.NearMe, t("Couldn’t find where you are")) {
            Hint(t("Check that location is turned on for this device, then try again."))
            again()
        }
        Fix.Found -> EmptyState(Icons.Rounded.NearMe, t("Nothing nearby")) {
            Hint(t("Items with a location within a kilometer of you show here."))
            again()
        }
        else -> EmptyState(Icons.Rounded.NearMe, t("Finding where you are…"))
    }
}

@Composable
private fun Hint(text: String) = Text(text, color = P.muted, textAlign = androidx.compose.ui.text.style.TextAlign.Center, style = MaterialTheme.typography.bodyMedium)

/** Under Nearby's list: how rough the position is, when that's why something farther away is listed, and *Look again*. */
@Composable
fun NearbyNote() {
    val model = LocalContext.current.model
    Column(Modifier.padding(16.dp)) {
        model.here?.accuracy?.takeIf { it > 1000 }?.let {
            Text(t("This device knows where you are only to within {distance}, so some of these may be farther away.", "distance" to distanceText(it)), color = P.muted, style = MaterialTheme.typography.bodySmall)
        }
        TextButton(onClick = { model.nearTurn++ }, enabled = model.fix != Fix.Looking) { Text(t("Look again")) }
    }
}

/** A location on an item's page: a tap copies it, like any other field, and its button says a maps app gets the place. */
@Composable
fun LocationRow(label: String, value: String) {
    val context = LocalContext.current
    val model = context.model
    val link = remember(value) { locationLink(value, "android") }
    val open = {
        if (runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }.isFailure) model.flash(t("No app on this device opens maps."))
    }
    Row(
        Modifier.fillMaxWidth().clickable { model.copy(value, label, sensitive = false) }.heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(label, color = P.muted, style = MaterialTheme.typography.labelMedium)
            Text(value, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.ContentOrLtr))
            if (link != null) Row(Modifier.clickable(role = Role.Button, onClick = open).heightIn(min = 48.dp).padding(end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Rounded.Map, null, tint = P.accent, modifier = Modifier.size(18.dp))
                Spacer(Modifier.size(6.dp))
                Text(t("Open in a maps app"), color = P.accent, style = MaterialTheme.typography.labelLarge)
            }
        }
        IconButton(onClick = { model.copyValue(value, label, sensitive = false) }) { Icon(Icons.Rounded.ContentCopy, t("Copy {label}", "label" to lower(label)), tint = P.accent) }
    }
}

/** Under a location's field in the editor: put this phone's position there, look the address up, and what Nearby needs. */
@Composable
fun LocationTools(value: String, onChange: (String) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    // As they are once an answer comes, not as they were when it was asked for.
    val now by rememberUpdatedState(value)
    val put by rememberUpdatedState(onChange)
    var busy by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    var lookUp by remember { mutableStateOf(false) }
    val here = askLocation { may ->
        if (!may) problem = t("Plaintext can’t see where you are. Allow location for Plaintext in this device’s settings, then try again.")
        else if (!busy) scope.launch {
            busy = true
            problem = null
            val p = try { whereAmI(context) } finally { busy = false }
            if (p != null) put(locationMoved(now, p.lat, p.lon)) else problem = t("Couldn’t find where you are. Check that location is turned on for this device, then try again.")
        }
    }
    val parts = remember(value) { locationParts(value) }
    Column {
        TextButton(onClick = here, enabled = !busy) {
            Icon(Icons.Rounded.MyLocation, null, Modifier.size(18.dp)); Spacer(Modifier.size(8.dp))
            Text(if (busy) t("Finding where you are…") else t("Use my current location"))
        }
        // The system's address service, where there is one (Google Play services, or what a phone without them has).
        if (remember { Geocoder.isPresent() } && parts.address.isNotEmpty()) TextButton(onClick = { lookUp = true }, enabled = !busy) {
            Icon(Icons.Rounded.Search, null, Modifier.size(18.dp)); Spacer(Modifier.size(8.dp))
            Text(t("Look up the address…"))
        }
        val hint = when {
            value.isBlank() -> null
            parts.lat == null -> t("An address alone doesn’t show in Nearby. Use your current location, or paste coordinates or a link from a maps app.")
            else -> t("Nearby shows this item when you’re within a kilometer of here.")
        }
        (problem ?: hint)?.let { Text(it, color = if (problem != null) P.warn else P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
    }
    if (lookUp) AlertDialog(
        onDismissRequest = { lookUp = false },
        title = { Text(t("Look up this address?")) },
        text = { Text(t("This device’s address service, usually Google’s, gets the address you typed. It learns nothing else about the item.")) },
        confirmButton = {
            TextButton(onClick = {
                lookUp = false
                scope.launch {
                    busy = true
                    problem = null
                    try {
                        @Suppress("DEPRECATION") // the one with a listener is Android 13's
                        val found = withContext(Dispatchers.IO) { Geocoder(context, appLocale()).getFromLocationName(parts.address, 1) }?.firstOrNull()
                        if (found != null) put(locationMoved(now, found.latitude, found.longitude)) else problem = t("No place found for that address.")
                    } catch (e: java.io.IOException) {
                        problem = t("Couldn’t look up that address. Check your connection, then try again.")
                    } finally { busy = false }
                }
            }) { Text(t("Look up")) }
        },
        dismissButton = { TextButton(onClick = { lookUp = false }) { Text(t("Cancel")) } },
    )
}
