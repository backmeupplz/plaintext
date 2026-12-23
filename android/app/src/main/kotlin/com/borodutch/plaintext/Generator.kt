package com.borodutch.plaintext

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoFixHigh
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.dp
import org.json.JSONObject
import uniffi.plaintext_ffi.GeneratedValue
import uniffi.plaintext_ffi.OwnName
import uniffi.plaintext_ffi.Recipe
import uniffi.plaintext_ffi.generatePassword
import uniffi.plaintext_ffi.passwordStrength
import kotlin.math.roundToInt

enum class GenKind { Random, Words, Pin }

/**
 * Whose password: an account's starts on memorable words (it gets typed) and can't be a PIN, which is always too weak
 * for one; an item's starts on random characters.
 */
enum class GenScope(val kind: GenKind, val kinds: List<GenKind>) {
    Account(GenKind.Words, listOf(GenKind.Random, GenKind.Words)),
    Item(GenKind.Random, GenKind.entries),
}

private val separators get() = listOf("-" to t("Hyphens"), "." to t("Periods"), "_" to t("Underscores"), " " to t("Spaces"), "," to t("Commas"))

/** The generator's settings, remembered per [GenScope]. */
data class GenOptions(
    val kind: GenKind,
    val length: Int = 20,
    val pinLength: Int = 6,
    val words: Int = 4,
    val digits: Boolean = true,
    val symbols: Boolean = true,
    val separator: String = "-",
    val capitalize: Boolean = false,
    val number: Boolean = false,
) {
    fun recipe() = when (kind) {
        GenKind.Random -> Recipe.Random(length.toUInt(), digits, symbols)
        GenKind.Words -> Recipe.Memorable(words.toUInt(), separator, capitalize, number)
        GenKind.Pin -> Recipe.Pin(pinLength.toUInt())
    }

    companion object {
        private fun Context.prefs() = getSharedPreferences("plaintext", Context.MODE_PRIVATE)

        fun load(context: Context, scope: GenScope): GenOptions {
            val d = GenOptions(scope.kind)
            val o = context.prefs().getString("gen.${scope.name}", null)?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return d
            return GenOptions(
                kind = scope.kinds.firstOrNull { it.name == o.optString("kind") } ?: d.kind,
                length = o.optInt("length", d.length).coerceIn(8, 64),
                pinLength = o.optInt("pinLength", d.pinLength).coerceIn(4, 12),
                words = o.optInt("words", d.words).coerceIn(3, 10),
                digits = o.optBoolean("digits", d.digits),
                symbols = o.optBoolean("symbols", d.symbols),
                separator = o.optString("separator", d.separator).takeIf { s -> separators.any { it.first == s } } ?: d.separator,
                capitalize = o.optBoolean("capitalize", d.capitalize),
                number = o.optBoolean("number", d.number),
            )
        }
    }

    fun save(context: Context, scope: GenScope) = context.prefs().edit().putString(
        "gen.${scope.name}",
        JSONObject().put("kind", kind.name).put("length", length).put("pinLength", pinLength).put("words", words)
            .put("digits", digits).put("symbols", symbols).put("separator", separator).put("capitalize", capitalize).put("number", number)
            .toString(),
    ).apply()
}

/**
 * A new password from the last settings used for [scope]. A new item ([prefill]) never starts with a PIN, even when the
 * last one generated was, so a PIN picked for a card doesn't become every new login's password.
 */
fun generateFor(context: Context, scope: GenScope, prefill: Boolean = false) = generatePassword(
    GenOptions.load(context, scope).let { if (prefill && it.kind == GenKind.Pin) it.copy(kind = GenKind.Random) else it }.recipe(),
)

/** The wand in a password field: opens the generator, and [onUse] gets the password the person picked. [site]: the website
 *  it's for, for the history. */
@Composable
fun GenerateOne(scope: GenScope, site: String = "", onUse: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    IconButton(onClick = { open = true }) { Icon(Icons.Rounded.AutoFixHigh, t("Generate a password"), tint = P.accent) }
    if (open) GeneratorSheet(scope, site, onDismiss = { open = false }) { open = false; onUse(it) }
}

/** The generator: a live preview with its strength, another one, copy, the options and Use. */
@Composable
private fun GeneratorSheet(scope: GenScope, site: String, onDismiss: () -> Unit, onUse: (String) -> Unit) {
    val context = LocalContext.current
    val model = context.model
    var opts by remember { mutableStateOf(GenOptions.load(context, scope)) }
    var password by remember { mutableStateOf(generatePassword(opts.recipe())) }
    var copied by remember { mutableStateOf(false) }
    // Never an account's own password: it opens the history.
    fun used() { if (scope == GenScope.Item) model.generated(password, username = false, site) }
    fun set(o: GenOptions) {
        opts = o
        o.save(context, scope)
        password = generatePassword(o.recipe())
        copied = false
    }
    Sheet(t("Generate a password"), onDismiss) {
        Card {
            Text(password, fontFamily = Mono, color = P.fg, style = MaterialTheme.typography.titleMedium.copy(textDirection = TextDirection.ContentOrLtr), modifier = Modifier.padding(16.dp).fillMaxWidth())
        }
        StrengthMeter(password)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SecondaryButton(t("Another one"), { set(opts) }, Modifier.weight(1f), icon = Icons.Rounded.Refresh)
            SecondaryButton(if (copied) t("Copied") else t("Copy"), { model.copy(password, t("Password")); used(); copied = true }, Modifier.weight(1f), icon = Icons.Rounded.ContentCopy)
        }
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            scope.kinds.forEachIndexed { i, k ->
                SegmentedButton(opts.kind == k, { set(opts.copy(kind = k)) }, SegmentedButtonDefaults.itemShape(i, scope.kinds.size)) {
                    Text(when (k) { GenKind.Random -> t("Characters"); GenKind.Words -> t("Words"); GenKind.Pin -> t("PIN") })
                }
            }
        }
        when (opts.kind) {
            GenKind.Random -> {
                NumberSlider(t("Length"), opts.length, 8..64) { set(opts.copy(length = it)) }
                SwitchRow(t("Digits"), opts.digits) { set(opts.copy(digits = it)) }
                SwitchRow(t("Symbols"), opts.symbols) { set(opts.copy(symbols = it)) }
            }
            GenKind.Words -> {
                NumberSlider(t("Words"), opts.words, 3..10) { set(opts.copy(words = it)) }
                SeparatorRow(opts.separator) { set(opts.copy(separator = it)) }
                SwitchRow(t("Capitalize"), opts.capitalize) { set(opts.copy(capitalize = it)) }
                SwitchRow(t("Add a number"), opts.number) { set(opts.copy(number = it)) }
            }
            GenKind.Pin -> NumberSlider(t("Length"), opts.pinLength, 4..12) { set(opts.copy(pinLength = it)) }
        }
        // An account password must be at least fair (what signup and change password ask for).
        val tooWeak = scope == GenScope.Account && passwordStrength(password).level < 1u
        if (tooWeak) Note(t("Too weak for your account password. Make it longer or add digits or symbols."))
        PrimaryButton(t("Use"), { used(); onUse(password) }, enabled = !tooWeak)
        if (scope == GenScope.Item) HistoryButton()
    }
}

/** The wand in a username field: a made-up one, or one of the person's own from their Identity items. */
@Composable
fun GenerateUsername(site: String, onUse: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    IconButton(onClick = { open = true }) { Icon(Icons.Rounded.AutoFixHigh, t("Generate a username"), tint = P.accent) }
    if (!open) return
    val model = LocalContext.current.model
    var name by remember { mutableStateOf(generatePassword(Recipe.Username)) }
    var copied by remember { mutableStateOf(false) }
    val own by produceState(emptyList<OwnName>()) { value = model.call { it.ownNames() } }
    fun use(value: String) { open = false; onUse(value) }
    Sheet(t("Generate a username"), { open = false }) {
        Card { Text(name, fontFamily = Mono, color = P.fg, style = MaterialTheme.typography.titleMedium.copy(textDirection = TextDirection.ContentOrLtr), modifier = Modifier.padding(16.dp).fillMaxWidth()) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SecondaryButton(t("Another one"), { name = generatePassword(Recipe.Username); copied = false }, Modifier.weight(1f), icon = Icons.Rounded.Refresh)
            SecondaryButton(if (copied) t("Copied") else t("Copy"), { model.copy(name, t("Username"), sensitive = false); model.generated(name, username = true, site); copied = true }, Modifier.weight(1f), icon = Icons.Rounded.ContentCopy)
        }
        PrimaryButton(t("Use"), { model.generated(name, username = true, site); use(name) })
        if (own.isNotEmpty()) {
            Text(t("From your identities"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            Group { own.forEach { NavRow(it.value, it.title) { use(it.value) } } }
        }
        HistoryButton()
    }
}

@Composable
private fun HistoryButton() {
    var open by remember { mutableStateOf(false) }
    TextButton(onClick = { open = true }) { Text(t("Generator history")) }
    if (open) HistorySheet { open = false }
}

/** What was generated and used here in the last 30 days (UI.md "The generator"), passwords hidden until revealed. */
@Composable
fun HistorySheet(onDismiss: () -> Unit) {
    val model = LocalContext.current.model
    var all by remember { mutableStateOf<List<GeneratedValue>?>(null) }
    var clearing by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { all = model.call { it.generatedHistory() } }
    Sheet(t("Generator history"), onDismiss) {
        Text(t("Passwords and usernames you generated and used in the last 30 days. They stay on this device."), color = P.muted, style = MaterialTheme.typography.bodyMedium)
        val made = all ?: return@Sheet
        if (made.isEmpty()) {
            Text(t("Nothing here yet. What you copy or use from the generator shows up here."), color = P.muted)
            return@Sheet
        }
        Group {
            made.forEach { g ->
                val what = if (g.username) t("Username") else t("Password")
                val about = listOf(g.site, if (g.username) what else "", dateText(g.at.toLong() * 1000)).filter { it.isNotEmpty() }.joinToString(" · ")
                FieldRow(about, g.value, secret = !g.username, mono = true, what = what, fromItem = false, onLarge = null)
            }
        }
        // It clears every account's: not for whoever added one at the lock screen while the others stay locked.
        if (!model.restricted) TextButton(onClick = { clearing = true }) { Text(t("Clear history"), color = P.danger) }
    }
    if (clearing && !model.restricted) AlertDialog(
        onDismissRequest = { clearing = false },
        title = { Text(t("Clear the generator history?")) },
        text = { Text(t("What’s in it is gone for good. Passwords you saved stay in your vaults.")) },
        confirmButton = {
            TextButton(onClick = {
                clearing = false
                model.act { model.call { it.clearGeneratedHistory() }; all = emptyList() }
            }) { Text(t("Clear history"), color = P.danger) }
        },
        dismissButton = { TextButton(onClick = { clearing = false }) { Text(t("Cancel")) } },
        containerColor = P.bg,
    )
}

/** A bottom sheet with a title over [content]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Sheet(title: String, onDismiss: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = P.bg, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(
            Modifier.navigationBarsPadding().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg)
            content()
        }
    }
}

/** A labeled slider over whole numbers; it reports only when the number changes. */
@Composable
private fun NumberSlider(label: String, value: Int, range: IntRange, onChange: (Int) -> Unit) {
    // Inset like SwitchRow, so the labels line up.
    Column(Modifier.padding(horizontal = 12.dp)) {
        Text("$label $value", color = P.muted)
        Slider(
            value.toFloat(), { val v = it.roundToInt(); if (v != value) onChange(v) },
            Modifier.semantics { contentDescription = label; stateDescription = "$value" },
            valueRange = range.first.toFloat()..range.last.toFloat(), steps = range.last - range.first - 1,
        )
    }
}

@Composable
private fun SeparatorRow(value: String, onChange: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Row(Modifier.padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(t("Separator"), Modifier.weight(1f), color = P.fg)
        Box {
            TextButton(onClick = { open = true }) {
                Text(separators.first { it.first == value }.second)
                Icon(Icons.Rounded.ExpandMore, null)
            }
            DropdownMenu(open, { open = false }) {
                separators.forEach { (s, name) -> DropdownMenuItem({ Text(name) }, { open = false; onChange(s) }) }
            }
        }
    }
}
