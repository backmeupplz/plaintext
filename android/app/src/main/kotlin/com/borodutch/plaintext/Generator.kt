package com.borodutch.plaintext

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.json.JSONObject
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

private val separators = listOf("-" to "Hyphens", "." to "Periods", "_" to "Underscores", " " to "Spaces", "," to "Commas")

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

/** "Generate one": opens the generator, and [onUse] gets the password the person picked. */
@Composable
fun GenerateOne(scope: GenScope, onUse: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    TextButton(onClick = { open = true }) {
        Icon(Icons.Rounded.AutoAwesome, null, Modifier.size(18.dp))
        Spacer(Modifier.size(6.dp))
        Text("Generate one")
    }
    if (open) GeneratorSheet(scope, onDismiss = { open = false }) { open = false; onUse(it) }
}

/** The generator: a live preview with its strength, another one, copy, the options and Use. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun GeneratorSheet(scope: GenScope, onDismiss: () -> Unit, onUse: (String) -> Unit) {
    val context = LocalContext.current
    val model = context.model
    var opts by remember { mutableStateOf(GenOptions.load(context, scope)) }
    var password by remember { mutableStateOf(generatePassword(opts.recipe())) }
    var copied by remember { mutableStateOf(false) }
    fun set(o: GenOptions) {
        opts = o
        o.save(context, scope)
        password = generatePassword(o.recipe())
        copied = false
    }
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = P.bg, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(
            Modifier.navigationBarsPadding().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("Generate a password", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg)
            Card {
                Text(password, fontFamily = Mono, color = P.fg, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(16.dp).fillMaxWidth())
            }
            StrengthMeter(password)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                SecondaryButton("Another one", { set(opts) }, Modifier.weight(1f), icon = Icons.Rounded.Refresh)
                SecondaryButton(if (copied) "Copied" else "Copy", { model.copy(password, "Password"); copied = true }, Modifier.weight(1f), icon = Icons.Rounded.ContentCopy)
            }
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                scope.kinds.forEachIndexed { i, k ->
                    SegmentedButton(opts.kind == k, { set(opts.copy(kind = k)) }, SegmentedButtonDefaults.itemShape(i, scope.kinds.size)) {
                        Text(when (k) { GenKind.Random -> "Characters"; GenKind.Words -> "Words"; GenKind.Pin -> "PIN" })
                    }
                }
            }
            when (opts.kind) {
                GenKind.Random -> {
                    NumberSlider("Length", opts.length, 8..64) { set(opts.copy(length = it)) }
                    SwitchRow("Digits", opts.digits) { set(opts.copy(digits = it)) }
                    SwitchRow("Symbols", opts.symbols) { set(opts.copy(symbols = it)) }
                }
                GenKind.Words -> {
                    NumberSlider("Words", opts.words, 3..10) { set(opts.copy(words = it)) }
                    SeparatorRow(opts.separator) { set(opts.copy(separator = it)) }
                    SwitchRow("Capitalize", opts.capitalize) { set(opts.copy(capitalize = it)) }
                    SwitchRow("Add a number", opts.number) { set(opts.copy(number = it)) }
                }
                GenKind.Pin -> NumberSlider("Length", opts.pinLength, 4..12) { set(opts.copy(pinLength = it)) }
            }
            // An account password must be at least fair (what signup and change password ask for).
            val tooWeak = scope == GenScope.Account && passwordStrength(password).level < 1u
            if (tooWeak) Note("Too weak for your account password. Make it longer or add digits or symbols.")
            PrimaryButton("Use", { onUse(password) }, enabled = !tooWeak)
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
        Text("Separator", Modifier.weight(1f), color = P.fg)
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
