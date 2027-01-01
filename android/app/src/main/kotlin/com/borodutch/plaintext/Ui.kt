package com.borodutch.plaintext

import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CenterAlignedTopAppBar
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.SuggestionChipDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.AndroidClipboard
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.collectLatest
import uniffi.plaintext_ffi.pickTag

/** The scroll of a keyed list of [items]. A keyed list holds on to its first visible row, so one that a sync (or a
 *  shorter search) puts above it would be off-screen: at the very top the list stays at the top, and shows it. */
@Composable
fun rememberListState(vararg items: Any?): LazyListState {
    val state = rememberLazyListState()
    // Not a LaunchedEffect: it has to be asked before the new rows are laid out, when the first row's place moves.
    DisposableEffect(*items) {
        if (state.firstVisibleItemIndex == 0 && state.firstVisibleItemScrollOffset == 0) state.requestScrollToItem(0)
        onDispose {}
    }
    return state
}

/** A screen with a back (or close) button and a title. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Screen(
    title: String,
    onBack: (() -> Unit)?,
    close: Boolean = false,
    actions: @Composable () -> Unit = {},
    bottom: @Composable () -> Unit = {},
    content: @Composable (Modifier) -> Unit,
) {
    Scaffold(
        containerColor = P.bg,
        topBar = {
            TopAppBar(
                // Its direction from its own letters: an item's title ("Disney+") keeps its order in a right-to-left bar.
                title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = LocalTextStyle.current.copy(textDirection = TextDirection.Content)) },
                navigationIcon = {
                    if (onBack != null) IconButton(onClick = onBack) {
                        Icon(if (close) Icons.Rounded.Close else Icons.AutoMirrored.Rounded.ArrowBack, if (close) t("Close") else t("Back"))
                    }
                },
                actions = { actions() },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = P.bg, titleContentColor = P.fg),
            )
        },
        bottomBar = bottom,
    ) { pad -> content(Modifier.padding(pad).fillMaxSize()) }
}

/** An onboarding step: big title, explanation, fields, and the actions pinned at the bottom. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun StepPage(
    title: String,
    subtitle: String? = null,
    onBack: (() -> Unit)?,
    actions: @Composable ColumnScope.() -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    Scaffold(
        containerColor = P.bg,
        topBar = {
            CenterAlignedTopAppBar(
                title = {},
                navigationIcon = { if (onBack != null) IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, t("Back")) } },
                colors = TopAppBarDefaults.centerAlignedTopAppBarColors(containerColor = P.bg),
            )
        },
    ) { pad ->
        Column(Modifier.padding(pad).fillMaxSize().imePadding(), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(
                Modifier.weight(1f).widthIn(max = 560.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp),
                verticalArrangement = Arrangement.spacedBy(20.dp),
            ) {
                if (title.isNotEmpty()) Text(title, style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold, color = P.fg)
                if (subtitle != null) Text(subtitle, color = P.muted, style = MaterialTheme.typography.bodyLarge)
                content()
            }
            Column(
                Modifier.widthIn(max = 560.dp).fillMaxWidth().navigationBarsPadding().padding(horizontal = 24.dp, vertical = 16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) { actions() }
        }
    }
}

enum class Input { Text, Username, Url, Password, Secret, Number }

/**
 * A labeled text field. [Input.Password] and [Input.Secret] hide what's typed (with an eye to show it) and tell the
 * keyboard not to learn or suggest it; [Input.Secret] is monospace (Secret Keys, codes).
 */
@Composable
fun Field(
    label: String,
    value: String,
    onChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    kind: Input = Input.Text,
    placeholder: String? = null,
    note: String? = null,
    mono: Boolean = false,
    singleLine: Boolean = true,
    revealed: Boolean? = null,
    /** Starts focused with its text selected, a suggestion to type over. */
    suggested: Boolean = false,
    /** Another number, along with a new [value], puts the caret at its end. */
    atEnd: Int = 0,
    onDone: (() -> Unit)? = null,
    trailing: @Composable (() -> Unit)? = null,
) {
    val secret = kind == Input.Password || kind == Input.Secret
    var show by remember { mutableStateOf(false) }
    val visible = revealed ?: show
    val context = LocalContext.current
    val base = LocalClipboard.current
    // Compose's text fields need the platform's AndroidClipboard, so anything else is left alone.
    val clipboard = remember(base, secret) { if (secret && base is AndroidClipboard) SensitiveClipboard(base, context.applicationContext) else base }
    // The field keeps its own selection, as BasicTextField(String) does: a changed value keeps it, clamped.
    var state by remember(atEnd) { mutableStateOf(TextFieldValue(value, if (suggested) TextRange(0, value.length) else if (atEnd > 0) TextRange(value.length) else TextRange.Zero)) }
    val focus = remember { FocusRequester() }
    if (suggested) LaunchedEffect(Unit) { focus.requestFocus() }
    val shown = state.copy(text = value)
    SideEffect { if (shown.selection != state.selection || shown.composition != state.composition) state = shown }
    var last by remember(value) { mutableStateOf(value) }
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        CompositionLocalProvider(LocalClipboard provides clipboard) { OutlinedTextField(
            value = shown,
            onValueChange = {
                state = if (kind == Input.Password && singleLine) wholeSelection(shown, it) else it
                if (it.text != last) {
                    last = it.text
                    onChange(it.text)
                }
            },
            label = { Text(label) },
            placeholder = placeholder?.let { { Text(it, color = P.muted) } },
            singleLine = singleLine,
            // Text with no letters to go by reads left to right in a right-to-left language too: `123!`, not `!123`.
            textStyle = (if (mono || kind == Input.Secret || (secret && visible)) TextStyle(fontFamily = Mono) else TextStyle.Default)
                .copy(textDirection = TextDirection.ContentOrLtr),
            visualTransformation = if (secret && !visible) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.None,
                autoCorrectEnabled = kind == Input.Text,
                keyboardType = when (kind) {
                    Input.Password, Input.Secret -> KeyboardType.Password
                    Input.Url -> KeyboardType.Uri
                    Input.Number -> KeyboardType.Number
                    Input.Username -> KeyboardType.Ascii
                    Input.Text -> KeyboardType.Text
                },
                imeAction = if (onDone != null) ImeAction.Done else ImeAction.Default,
            ),
            keyboardActions = KeyboardActions(onDone = { onDone?.invoke() }),
            trailingIcon = trailing ?: if (secret && revealed == null) {
                {
                    IconButton(onClick = { show = !show }) {
                        Icon(if (show) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility, if (show) t("Hide") else t("Show"), tint = P.muted)
                    }
                }
            } else null,
            shape = RoundedCornerShape(8.dp),
            colors = OutlinedTextFieldDefaults.colors(
                unfocusedContainerColor = P.surface, focusedContainerColor = P.surface,
                unfocusedBorderColor = P.line, focusedBorderColor = P.accent,
                focusedLabelColor = P.accent, unfocusedLabelColor = P.muted,
            ),
            modifier = Modifier.fillMaxWidth().focusRequester(focus),
        ) }
        if (note != null) Text(note, color = P.muted, style = MaterialTheme.typography.bodySmall)
    }
}

/** The tags typed in a field of them, without the space after each comma. */
fun splitTags(text: String) = text.split(",").map { it.trimStart() }

/** What the field shows for [tags]: as [typed] for as long as that's what they are, so "a,b" doesn't turn into "a, b"
 *  under the caret. */
fun tagsText(typed: String, tags: List<String>) = typed.takeIf { splitTags(it) == tags } ?: tags.joinToString(", ")

/** A field of tags separated by commas. While it has the keyboard, the tags in use that fit the last one being typed are
 *  chips under it (`suggest_tags`): picking one puts it in place of that, ready for the next. */
@Composable
fun TagsField(label: String, tags: List<String>, onChange: (List<String>) -> Unit, modifier: Modifier = Modifier, note: String? = null) {
    val model = LocalContext.current.model
    var typed by remember { mutableStateOf("") }
    val text = tagsText(typed, tags)
    var picked by remember { mutableIntStateOf(0) }
    var focused by remember { mutableStateOf(false) }
    val field = remember { FocusRequester() }
    val view = remember { BringIntoViewRequester() }
    val chips = remember(text, focused, model.version) { if (focused) model.core.suggestTags(text) else emptyList() }
    Column(modifier.fillMaxWidth().onFocusChanged { focused = it.hasFocus }.bringIntoViewRequester(view), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Field(label, text, { typed = it; onChange(splitTags(it)) }, Modifier.focusRequester(field).focusGroup(), atEnd = picked)
        if (chips.isNotEmpty()) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                chips.forEach { tag ->
                    SuggestionChip(
                        {
                            typed = pickTag(text, tag)
                            picked++
                            onChange(splitTags(typed))
                            // From a keyboard's Tab and Return too.
                            field.requestFocus()
                        },
                        { Text(tag, maxLines = 1, overflow = TextOverflow.Ellipsis, style = LocalTextStyle.current.copy(textDirection = TextDirection.Content)) },
                        colors = SuggestionChipDefaults.suggestionChipColors(labelColor = P.fg),
                    )
                }
            }
            // The keyboard coming up keeps only the field itself in sight.
            val ime = WindowInsets.ime
            val density = LocalDensity.current
            LaunchedEffect(chips.size) { snapshotFlow { ime.getBottom(density) }.collectLatest { view.bringIntoView() } }
        }
        if (note != null) Text(note, color = P.muted, style = MaterialTheme.typography.bodySmall)
    }
}

/** A secret field's own Copy and Cut go through [Clipboard.copy], so they're marked sensitive and cleared like the Copy buttons. */
private class SensitiveClipboard(private val base: AndroidClipboard, private val context: android.content.Context) : AndroidClipboard by base {
    override suspend fun setClipEntry(clipEntry: ClipEntry?) {
        val text = clipEntry?.clipData?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text
        if (text == null) return base.setClipEntry(clipEntry)
        val model = context.model
        Clipboard.copy(context, text.toString(), sensitive = true, model.vault.clipboardSeconds, model.scope)
    }
}

/**
 * A password is copied whole: a double tap picks one "word" of it (a password with symbols has several, split at
 * them), and its Copy then took only that part. A selection made from a caret selects all of it instead; dragging a
 * handle afterwards can still narrow it.
 */
fun wholeSelection(old: TextFieldValue, new: TextFieldValue) =
    if (new.selection.collapsed || !old.selection.collapsed || new.text != old.text) new
    else new.copy(selection = TextRange(0, new.text.length))

/** `alex@vault.example.com` */
fun accountLabel(server: String, username: String) = "$username@${server.substringAfter("://")}"

/** Dates in the app's language, which below Android 13 isn't the process's default locale. */
fun appLocale(): java.util.Locale = L10n.res?.configuration?.locales?.get(0) ?: java.util.Locale.getDefault()
fun dateText(ms: Long): String = java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.MEDIUM, java.text.DateFormat.SHORT, appLocale()).format(java.util.Date(ms))
/** How the system's region writes 22 November 2033 as a short date, which tells the core the format of its dates
 *  ([uniffi.plaintext_ffi.dateShown], [uniffi.plaintext_ffi.dateTyped]). Not the app's language, which from Android 13 on is every locale the
 *  app's own resources know. */
fun dateSample(c: android.content.Context): String = dateSample(
    if (android.os.Build.VERSION.SDK_INT >= 33) c.getSystemService(android.app.LocaleManager::class.java).systemLocales[0]
    else android.content.res.Resources.getSystem().configuration.locales[0],
)
fun dateSample(region: java.util.Locale): String =
    java.text.DateFormat.getDateInstance(java.text.DateFormat.SHORT, region).format(java.util.GregorianCalendar(2033, 10, 22).time)
fun dayText(seconds: Long): String = java.text.DateFormat.getDateInstance(java.text.DateFormat.MEDIUM, appLocale()).format(java.util.Date(seconds * 1000))

/** Asks before [go], whose button says [label]. */
@Composable
fun Confirm(title: String, text: String, label: String, onDismiss: () -> Unit, danger: Boolean = true, go: () -> Unit) = AlertDialog(
    onDismissRequest = onDismiss,
    title = { Text(title) },
    text = { Text(text, Modifier.verticalScroll(rememberScrollState())) },
    confirmButton = { TextButton(modifier = Modifier.unobscured(), onClick = { onDismiss(); go() }) { Text(label, color = if (danger) P.danger else P.accent) } },
    dismissButton = { TextButton(onClick = onDismiss) { Text(t("Cancel")) } },
)

@Composable
fun RowSpaced(content: @Composable () -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) { content() }
}

/** The small *Send feedback* link at the foot of the first-run and unlock screens, where people get stuck. */
@Composable
fun FeedbackLink() {
    val model = androidx.compose.ui.platform.LocalContext.current.model
    androidx.compose.material3.TextButton(onClick = { model.sendFeedback() }) { Text(t("Send feedback"), color = P.muted, style = MaterialTheme.typography.bodySmall) }
}
