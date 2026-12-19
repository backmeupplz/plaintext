package com.borodutch.plaintext

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccountBalance
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Archive
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Badge
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Feedback
import androidx.compose.material.icons.rounded.CreditCard
import androidx.compose.material.icons.rounded.CurrencyBitcoin
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.DirectionsCar
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Password
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.StickyNote2
import androidx.compose.material.icons.rounded.Storage
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material.icons.rounded.Wifi
import androidx.compose.material.icons.rounded.Api
import androidx.compose.material.icons.rounded.CardMembership
import androidx.compose.material.icons.rounded.FlightTakeoff
import androidx.compose.material.icons.rounded.VerifiedUser
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.plaintext_ffi.ItemSummary
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.itemKinds

/** One consistent icon per item kind. */
fun kindIcon(kind: String): ImageVector = when (kind) {
    "login" -> Icons.Rounded.Language
    "password" -> Icons.Rounded.Password
    "note" -> Icons.Rounded.StickyNote2
    "card" -> Icons.Rounded.CreditCard
    "identity" -> Icons.Rounded.Person
    "document" -> Icons.Rounded.Description
    "ssh_key" -> Icons.Rounded.Terminal
    "api_credential" -> Icons.Rounded.Api
    "bank" -> Icons.Rounded.AccountBalance
    "database" -> Icons.Rounded.Storage
    "server" -> Icons.Rounded.Dns
    "wifi" -> Icons.Rounded.Wifi
    "passport" -> Icons.Rounded.FlightTakeoff
    "driver_license" -> Icons.Rounded.DirectionsCar
    "membership" -> Icons.Rounded.CardMembership
    "crypto_wallet" -> Icons.Rounded.CurrencyBitcoin
    "software_license" -> Icons.Rounded.VerifiedUser
    else -> Icons.Rounded.Key
}

/** A kind's name in the app's language (the core's names are in the translations). */
fun kindName(kind: String) = itemKinds().firstOrNull { it.id == kind }?.name?.let { t(it) } ?: kind.replace('_', ' ').replaceFirstChar { it.uppercase() }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ItemsScreen() {
    val model = LocalContext.current.model
    var picking by remember { mutableStateOf(false) }
    Scaffold(
        containerColor = P.bg,
        topBar = {
            Column(Modifier.background(P.bg).statusBarsPadding()) {
                Row(Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    VaultMenu()
                    Spacer(Modifier.weight(1f))
                    if (model.syncing) androidx.compose.material3.CircularProgressIndicator(Modifier.size(18.dp).padding(end = 4.dp), strokeWidth = 2.dp)
                    // *Send feedback* (UI.md "Feedback"); a wide window's rail has it at its foot too.
                    IconButton(onClick = { model.sendFeedback() }) { Icon(Icons.Rounded.Feedback, t("Send feedback"), tint = P.muted) }
                }
                SearchField()
            }
        },
        floatingActionButton = {
            if (model.accounts.isNotEmpty()) FloatingActionButton(onClick = { picking = true }, containerColor = P.accent, contentColor = P.accentFg) {
                Icon(Icons.Rounded.Add, t("New item"))
            }
        },
    ) { pad ->
        PullToRefreshBox(isRefreshing = model.syncing, onRefresh = { model.syncAll(asked = true) }, modifier = Modifier.padding(pad).fillMaxSize()) {
            if (model.items.isEmpty()) {
                Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.Center) {
                    if (model.query.isEmpty() && model.filter == Filter.All) {
                        EmptyState(Icons.Rounded.Key, t("Add your first login, or import from 1Password or Bitwarden.")) {
                            Column(Modifier.widthIn(max = 280.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                PrimaryButton(t("Add a login"), { model.newItem("login") })
                                SecondaryButton(t("Import"), { model.open(Route.Import) })
                            }
                        }
                    } else if (model.query.isEmpty() && model.filter == Filter.Trash) {
                        EmptyState(Icons.Rounded.Delete, TRASH_NOTE)
                    } else {
                        EmptyState(Icons.Rounded.Search, if (model.query.isEmpty()) t("Nothing here yet.") else t("Nothing matches “{query}”.", "query" to model.query))
                    }
                }
            } else {
                val favorites = if (model.filter == Filter.Favorites || model.filter == Filter.Trash || model.vault.sortRecent) emptyList() else model.items.filter { it.favorite }
                val rest = model.items.filter { it !in favorites }
                // The item open beside the list on a wide window (under the editor, if one is open over it).
                val open = (model.stack.lastOrNull { it !is Route.Edit } as? Route.Item)?.ref
                LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 96.dp)) {
                    if (favorites.isNotEmpty()) {
                        item { SectionTitle(t("Favorites")) }
                        items(favorites, key = { "f/" + it.ref.key }) { ItemRow(it, selected = it.ref == open) }
                        item { SectionTitle(t("All items")) }
                    }
                    items(rest, key = { it.ref.key }) { ItemRow(it, selected = it.ref == open) }
                    if (model.filter == Filter.Trash) item { Text(TRASH_NOTE, color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(16.dp)) }
                }
            }
        }
    }
    if (picking) KindPicker(onDismiss = { picking = false }) { kind -> picking = false; model.newItem(kind) }
}

private val TRASH_NOTE get() = t("Deleted items stay here for 30 days, then they're deleted for good.")

/** The vault picker: All items, Favorites, each account's vaults, Archive, Recently Deleted. */
@Composable
private fun VaultMenu() {
    val model = LocalContext.current.model
    var open by remember { mutableStateOf(false) }
    val title = when (val f = model.filter) {
        Filter.All -> t("All items")
        Filter.Favorites -> t("Favorites")
        Filter.Archive -> t("Archive")
        Filter.Trash -> t("Recently Deleted")
        is Filter.Vault -> model.vault(f.account, f.id)?.name?.let(::vaultName) ?: t("Vault")
    }
    Box {
        Row(
            Modifier.clip(RoundedCornerShape(8.dp)).clickable { open = true }.padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg)
            Icon(Icons.Rounded.ExpandMore, t("Choose vault"), tint = P.muted)
        }
        DropdownMenu(open, { open = false }) {
            fun pick(f: Filter) { model.filter = f; model.reload(); open = false }
            DropdownMenuItem({ Text(t("All items")) }, { pick(Filter.All) }, leadingIcon = { Icon(Icons.Rounded.Key, null) })
            DropdownMenuItem({ Text(t("Favorites")) }, { pick(Filter.Favorites) }, leadingIcon = { Icon(Icons.Rounded.Star, null) })
            model.accounts.forEach { a ->
                HorizontalDivider()
                if (model.accounts.size > 1) Text(accountLabel(a.server, a.username), color = P.muted, style = MaterialTheme.typography.labelMedium.copy(textDirection = TextDirection.ContentOrLtr), modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp))
                model.vaults.filter { it.accountId == a.id }.forEach { v ->
                    DropdownMenuItem(
                        { Text(vaultName(v.name)) }, { pick(Filter.Vault(v.accountId, v.id)) },
                        leadingIcon = { Icon(if (v.members.size > 1) Icons.Rounded.Group else Icons.Rounded.Lock, null) },
                        trailingIcon = { Text("${v.itemCount}", color = P.muted) },
                    )
                }
            }
            HorizontalDivider()
            DropdownMenuItem({ Text(t("Archive")) }, { pick(Filter.Archive) }, leadingIcon = { Icon(Icons.Rounded.Archive, null) })
            DropdownMenuItem({ Text(t("Recently Deleted")) }, { pick(Filter.Trash) }, leadingIcon = { Icon(Icons.Rounded.Delete, null) })
        }
    }
}

@Composable
private fun SearchField() {
    val model = LocalContext.current.model
    TextField(
        value = model.query, onValueChange = { model.query = it; model.reload() },
        placeholder = { Text(t("Search")) }, singleLine = true,
        leadingIcon = { Icon(Icons.Rounded.Search, null, tint = P.muted) },
        trailingIcon = { if (model.query.isNotEmpty()) IconButton(onClick = { model.query = ""; model.reload() }) { Icon(Icons.Rounded.Close, t("Clear search"), tint = P.muted) } },
        shape = RoundedCornerShape(10.dp),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = P.surface, unfocusedContainerColor = P.surface,
            focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent,
        ),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

/**
 * A row: monogram, title, secondary line. Tap opens it; long-press shows the quick actions; swiping right copies
 * the password, swiping left adds to or removes from Favorites.
 */
@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
@Composable
fun ItemRow(s: ItemSummary, selected: Boolean = false, onClick: (() -> Unit)? = null) {
    val model = LocalContext.current.model
    var menu by remember { mutableStateOf(false) }
    val multi = model.accounts.size > 1 || model.vaults.size > 1
    val secondary = if (model.filter is Filter.Vault || !multi) s.subtitle else listOf(s.subtitle, s.vaultName.ifEmpty { null }?.let(::vaultName).orEmpty()).filter { it.isNotEmpty() }.joinToString(" · ")
    val trashed = s.trashed > 0uL
    // Each flag change sends both flags as they are now: one waits for the other, or it would undo it.
    val flagging = "flags/${s.ref.key}" in model.running
    val current by rememberUpdatedState(s)
    val state = rememberSwipeToDismissBoxState(confirmValueChange = {
        val s = current
        when (it) {
            SwipeToDismissBoxValue.StartToEnd -> if (s.hasPassword) model.copyField(s.ref, "password")
            SwipeToDismissBoxValue.EndToStart -> model.setFlags(s.ref, !s.favorite, s.archived)
            else -> {}
        }
        false
    })
    val actions = buildList {
        if (s.hasUsername) add(CustomAccessibilityAction(t("Copy username")) { model.copyField(s.ref, "username"); true })
        if (s.hasPassword) add(CustomAccessibilityAction(t("Copy password")) { model.copyField(s.ref, "password"); true })
        if (s.hasTotp) add(CustomAccessibilityAction(t("Copy one-time code")) { model.copyField(s.ref, "totp"); true })
        if (!trashed && !flagging) add(CustomAccessibilityAction(if (s.favorite) t("Remove from Favorites") else t("Add to Favorites")) { model.setFlags(s.ref, !s.favorite, s.archived); true })
    }
    SwipeToDismissBox(
        state = state,
        enableDismissFromStartToEnd = s.hasPassword && onClick == null,
        enableDismissFromEndToStart = onClick == null && !trashed && !flagging,
        backgroundContent = {
            val toEnd = state.dismissDirection == SwipeToDismissBoxValue.StartToEnd
            Row(
                Modifier.fillMaxSize().background(if (toEnd) P.accent else P.warn).padding(horizontal = 24.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = if (toEnd) Arrangement.Start else Arrangement.End,
            ) {
                Text(if (toEnd) t("Copy password") else if (s.favorite) t("Unfavorite") else t("Favorite"), color = P.accentFg, fontWeight = FontWeight.SemiBold)
            }
        },
    ) {
        Box {
            Row(
                Modifier.fillMaxWidth().background(if (selected) P.code else P.bg)
                    .combinedClickable(onClick = { onClick?.invoke() ?: model.open(Route.Item(s.ref)) }, onLongClick = { if (onClick == null) menu = true })
                    .semantics { customActions = actions; if (selected) this.selected = true }
                    .heightIn(min = 60.dp).padding(horizontal = 16.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Monogram(s.title)
                Column(Modifier.weight(1f)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        // Its direction from its own letters: "Disney+", not "+Disney", in a right-to-left list.
                        Text(s.title.ifEmpty { t("Untitled") }, color = P.fg, style = MaterialTheme.typography.bodyLarge.copy(textDirection = TextDirection.Content), fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                        if (s.favorite) { Spacer(Modifier.width(4.dp)); Icon(Icons.Rounded.Star, t("Favorite"), tint = Color(0xFFE0A800), modifier = Modifier.size(14.dp)) }
                    }
                    if (secondary.isNotEmpty()) Text(secondary, color = P.muted, style = MaterialTheme.typography.bodyMedium.copy(textDirection = TextDirection.ContentOrLtr), maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            DropdownMenu(menu, { menu = false }) {
                if (s.hasUsername) DropdownMenuItem({ Text(t("Copy username")) }, { model.copyField(s.ref, "username"); menu = false })
                if (s.hasPassword) DropdownMenuItem({ Text(t("Copy password")) }, { model.copyField(s.ref, "password"); menu = false })
                if (s.hasTotp) DropdownMenuItem({ Text(t("Copy one-time code")) }, { model.copyField(s.ref, "totp"); menu = false })
                HorizontalDivider()
                if (trashed) {
                    val canWrite = model.vault(s.accountId, s.vaultId)?.role.let { it != null && it != Role.READER }
                    if (canWrite) DropdownMenuItem({ Text(t("Restore")) }, { model.restore(s.ref); menu = false })
                    if (canWrite) DropdownMenuItem({ Text(t("Delete for good"), color = P.danger) }, { model.purging = s; menu = false })
                } else {
                    DropdownMenuItem({ Text(if (s.favorite) t("Remove from Favorites") else t("Add to Favorites")) }, { model.setFlags(s.ref, !s.favorite, s.archived); menu = false }, enabled = !flagging)
                    DropdownMenuItem({ Text(if (s.archived) t("Unarchive") else t("Archive")) }, { model.setFlags(s.ref, s.favorite, !s.archived); menu = false }, enabled = !flagging)
                    DropdownMenuItem({ Text(t("Edit")) }, { model.edit(s.ref); menu = false })
                    DropdownMenuItem({ Text(t("Delete"), color = P.danger) }, { model.delete(s.ref, s.title); menu = false })
                }
            }
        }
    }
}

/** New item: a grid of kinds, Login first. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun KindPicker(onDismiss: () -> Unit, onPick: (String) -> Unit) {
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = P.bg, sheetState = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Text(t("New item"), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg, modifier = Modifier.padding(horizontal = 24.dp))
        LazyVerticalGrid(GridCells.Adaptive(96.dp), Modifier.navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            items(itemKinds(), key = { it.id }) { k ->
                Column(
                    Modifier.clip(RoundedCornerShape(12.dp)).background(if (k.id == "login") P.code else P.surface).clickable { onPick(k.id) }.padding(vertical = 14.dp, horizontal = 6.dp),
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(kindIcon(k.id), null, tint = P.accent)
                    Text(t(k.name), color = P.fg, style = MaterialTheme.typography.labelMedium, textAlign = TextAlign.Center, maxLines = 2)
                }
            }
        }
    }
}
