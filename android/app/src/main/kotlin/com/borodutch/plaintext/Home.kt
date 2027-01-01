package com.borodutch.plaintext

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridItemSpanScope
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccountBalance
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Api
import androidx.compose.material.icons.rounded.Archive
import androidx.compose.material.icons.rounded.Article
import androidx.compose.material.icons.rounded.Badge
import androidx.compose.material.icons.rounded.CalendarMonth
import androidx.compose.material.icons.rounded.CardMembership
import androidx.compose.material.icons.rounded.Category
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.CreditCard
import androidx.compose.material.icons.rounded.CurrencyBitcoin
import androidx.compose.material.icons.rounded.DashboardCustomize
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.DirectionsCar
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.Feedback
import androidx.compose.material.icons.rounded.Flight
import androidx.compose.material.icons.rounded.FlightTakeoff
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Home
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.LockOpen
import androidx.compose.material.icons.rounded.Mail
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.NearMe
import androidx.compose.material.icons.rounded.Password
import androidx.compose.material.icons.rounded.People
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Phone
import androidx.compose.material.icons.rounded.PhotoCamera
import androidx.compose.material.icons.rounded.Place
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Sell
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.SportsEsports
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.StickyNote2
import androidx.compose.material.icons.rounded.Storage
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material.icons.rounded.VerifiedUser
import androidx.compose.material.icons.rounded.Wifi
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.first
import uniffi.plaintext_ffi.ItemData
import uniffi.plaintext_ffi.ItemSummary
import uniffi.plaintext_ffi.MergePreview
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.TemplateData
import uniffi.plaintext_ffi.codeSetup
import uniffi.plaintext_ffi.itemFromTemplate
import uniffi.plaintext_ffi.itemKinds
import uniffi.plaintext_ffi.itemTemplate
import uniffi.plaintext_ffi.newItemId
import uniffi.plaintext_ffi.ownKind

/** One consistent icon per item kind; [icon]: the one of the template it's from (`templateIcons`), if any. */
fun kindIcon(kind: String, icon: String = ""): ImageVector = when (icon) {
    "key" -> Icons.Rounded.Key
    "home" -> Icons.Rounded.Home
    "heart" -> Icons.Rounded.Favorite
    "star" -> Icons.Rounded.Star
    "people" -> Icons.Rounded.People
    "phone" -> Icons.Rounded.Phone
    "mail" -> Icons.Rounded.Mail
    "calendar" -> Icons.Rounded.CalendarMonth
    "clock" -> Icons.Rounded.Schedule
    "camera" -> Icons.Rounded.PhotoCamera
    "computer" -> Icons.Rounded.Computer
    "document" -> Icons.Rounded.Article
    "game" -> Icons.Rounded.SportsEsports
    "music" -> Icons.Rounded.MusicNote
    "plane" -> Icons.Rounded.Flight
    "place" -> Icons.Rounded.Place
    else -> builtinIcon(kind)
}

private fun builtinIcon(kind: String): ImageVector = when (kind) {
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
    // Someone's own kind, or one newer than this app.
    else -> Icons.Rounded.DashboardCustomize
}

/** A built-in kind's name in the app's language (the core's names are in the translations); someone's own as they typed it. */
fun kindName(kind: String) = ownKind(kind) ?: itemKinds().firstOrNull { it.id == kind }?.name?.let { t(it) } ?: kind

/** The vault menu's name for a kind of item, as the Linux app's sidebar says it. */
fun kindPlural(kind: String) = when (kind) {
    "login" -> t("Logins")
    "password" -> t("Passwords")
    "note" -> t("Secure Notes")
    "card" -> t("Payment Cards")
    "identity" -> t("Identities")
    "document" -> t("Documents")
    "ssh_key" -> t("SSH Keys")
    "api_credential" -> t("API Credentials")
    "bank" -> t("Bank Accounts")
    "database" -> t("Databases")
    "server" -> t("Servers")
    "wifi" -> t("Wi-Fi Networks")
    "passport" -> t("Passports")
    "driver_license" -> t("Driver Licenses")
    "membership" -> t("Memberships")
    "crypto_wallet" -> t("Crypto Wallets")
    "software_license" -> t("Software Licenses")
    // Someone's own kind, or one newer than this app: its name.
    else -> kindName(kind)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ItemsScreen() {
    val model = LocalContext.current.model
    var picking by remember { mutableStateOf(false) }
    // Where Move to vault… is choosing a vault for the selection.
    var targeting by remember { mutableStateOf(false) }
    var merging by remember { mutableStateOf<MergePreview?>(null) }
    // Back ends a search before it leaves the app. Not from an item open beside the list: that closes first.
    val focus = LocalFocusManager.current
    BackHandler(enabled = model.query.isNotEmpty() && model.stack.isEmpty()) { model.query = ""; model.requery(); focus.clearFocus() }
    // Selecting many (UI.md "Selecting many"): Back goes back to one item first.
    BackHandler(enabled = model.selecting) { model.endSelection() }
    Scaffold(
        containerColor = P.bg,
        topBar = {
            Column(Modifier.background(P.bg).statusBarsPadding()) {
                Row(Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = 4.dp).heightIn(min = 52.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (model.selecting) {
                        IconButton(onClick = { model.endSelection() }) { Icon(Icons.Rounded.Close, t("Cancel"), tint = P.fg) }
                        Text(t("{n} items selected", "n" to model.picked.size), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite })
                        TextButton(onClick = { model.picked = model.items.mapTo(HashSet()) { it.ref } }, enabled = model.picked.size < model.items.size) { Text(t("Select All")) }
                        IconButton(onClick = { model.sendFeedback() }) { Icon(Icons.Rounded.Feedback, t("Send feedback"), tint = P.muted) }
                    } else {
                        VaultMenu(Modifier.weight(1f))
                        if (model.syncing) androidx.compose.material3.CircularProgressIndicator(Modifier.size(18.dp).padding(end = 4.dp), strokeWidth = 2.dp)
                        // Recently Deleted's list acts on one item at a time.
                        if (model.items.isNotEmpty() && model.filter != Filter.Trash) TextButton(onClick = { model.selecting = true }) { Text(t("Select")) }
                        (model.filter as? Filter.Tag)?.let { TagMenu(it.name) }
                        // *Send feedback* (UI.md "Feedback"); a wide window's rail has it at its foot too.
                        IconButton(onClick = { model.sendFeedback() }) { Icon(Icons.Rounded.Feedback, t("Send feedback"), tint = P.muted) }
                    }
                }
                SearchField()
                if (!model.selecting && model.kinds.size > 1 && (model.filter == Filter.All || model.filter is Filter.Kind)) KindChips()
                if (!model.selecting) (model.filter as? Filter.Vault)?.let { model.vault(it.account, it.id) }?.let { VaultBar(it) }
            }
        },
        bottomBar = {
            if (model.selecting) {
                val refs = model.picked.toList()
                // Only with something you can change picked, and not while a batch of them is on its way.
                val can = refs.any { model.canEdit(it.account, it.vault) } && listOf("items-delete", Model.MOVING, Model.MERGING).none { it in model.running }
                val off = model.mergeOff(model.picked)
                Column(Modifier.fillMaxWidth().background(P.surface).padding(horizontal = 8.dp, vertical = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    // Three long words (German) wrap onto a second line instead of squeezing.
                    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        TextButton(onClick = { targeting = true }, enabled = can && moveTargets(model, refs).isNotEmpty()) { Text(t("Move to vault…")) }
                        TextButton(onClick = { merging = model.mergePreview(refs) }, enabled = can && refs.distinctBy { it.item }.size > 1 && off == null) { Text(t("Merge…")) }
                        TextButton(onClick = { model.deleteMany(refs) }, enabled = can) { Text(t("Delete"), color = if (can) P.danger else P.muted) }
                    }
                    if (off != null) Text(off, color = P.muted, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center, modifier = Modifier.padding(start = 8.dp, end = 8.dp, bottom = 8.dp))
                }
            }
        },
        floatingActionButton = {
            if (model.accounts.isNotEmpty() && !model.selecting) FloatingActionButton(onClick = { picking = true }, containerColor = P.accent, contentColor = P.accentFg) {
                Icon(Icons.Rounded.Add, t("New item"))
            }
        },
    ) { pad ->
        PullToRefreshBox(isRefreshing = model.syncing, onRefresh = { if (model.filter == Filter.Nearby) model.nearTurn++; model.syncAll(asked = true) }, modifier = Modifier.padding(pad).fillMaxSize()) {
            if (model.items.isEmpty()) {
                Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.Center) {
                    if (model.query.isEmpty() && model.filter == Filter.Nearby) {
                        NearbyEmpty()
                    } else if (model.query.isEmpty() && model.filter == Filter.All) {
                        EmptyState(Icons.Rounded.Key, t("Add your first login, or import from 1Password or Bitwarden.")) {
                            Column(Modifier.widthIn(max = 280.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                PrimaryButton(t("Add a login"), { model.newItem("login") })
                                SecondaryButton(t("Import"), { model.openImport() })
                            }
                        }
                    } else if (model.query.isEmpty() && model.filter == Filter.Trash) {
                        EmptyState(Icons.Rounded.Delete, TRASH_NOTE)
                    } else {
                        EmptyState(Icons.Rounded.Search, if (model.query.isEmpty()) t("Nothing here yet.") else t("Nothing matches “{query}”.", "query" to model.query)) {
                            // An empty vault you can add to offers Import, which starts on it.
                            val v = (model.filter as? Filter.Vault)?.let { model.vault(it.account, it.id) }
                            if (model.query.isEmpty() && v?.role != null && v.role != Role.READER) {
                                SecondaryButton(t("Import into {name}…", "name" to vaultName(v.name)), { model.openImport() }, Modifier.widthIn(max = 280.dp))
                            }
                            if (model.query.isNotEmpty()) SecondaryButton(t("Clear search"), { model.query = ""; model.requery() }, Modifier.widthIn(max = 280.dp))
                        }
                    }
                }
            } else {
                val favorites = if (model.filter == Filter.Favorites || model.filter == Filter.Trash || model.filter == Filter.Nearby || model.vault.sortRecent) emptyList() else model.items.filter { it.favorite }
                // By the flag, not `!in favorites`: that compares every item with every favorite (an ANR at 20,000 favorites).
                val rest = if (favorites.isEmpty()) model.items else model.items.filter { !it.favorite }
                // The item open beside the list on a wide window (under the editor, if one is open over it).
                val open = (model.stack.lastOrNull { !it.isEditor } as? Route.Item)?.ref
                val state = rememberListState(model.items)
                // Another list, or order, starts at its top, also one chosen while an item covered this one. Its hash: a
                // tag's name stays out of the saved state.
                val list = listOf(model.filter, model.vault.sortRecent).hashCode()
                var placed by rememberSaveable { mutableIntStateOf(list) }
                DisposableEffect(list) {
                    if (placed != list) { placed = list; state.requestScrollToItem(0) }
                    onDispose {}
                }
                LazyColumn(Modifier.fillMaxSize(), state, contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 96.dp)) {
                    if (favorites.isNotEmpty()) {
                        item { SectionTitle(t("Favorites")) }
                        items(favorites, key = { "f/" + it.ref.key }) { ListRow(it, open) }
                        item { SectionTitle(t("All items")) }
                    }
                    items(rest, key = { it.ref.key }) { ListRow(it, open) }
                    if (model.filter == Filter.Nearby) item { NearbyNote() }
                    if (model.filter == Filter.Trash) item { Text(TRASH_NOTE, color = P.muted, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(16.dp)) }
                }
            }
        }
    }
    if (model.filter == Filter.Nearby) NearbyLook()
    if (picking) KindPicker(onDismiss = { picking = false }) { data -> picking = false; model.newItem(data) }
    merging?.let { MergeDialog(it) { merging = null } }
    if (targeting) {
        val refs = model.picked.toList()
        MoveDialog(moveTargets(model, refs), onDismiss = { targeting = false }) { v -> targeting = false; model.moveMany(refs, v) }
    }
}

/** A site's *Open in authenticator app* (DESIGN "One-time code links"): the login the code goes in, the likeliest first.
 *  The editor opens with it, and nothing is saved until Save. */
@Composable
fun CodeScreen(link: String) {
    val model = LocalContext.current.model
    var query by remember { mutableStateOf("") }
    val setup = remember(link) { codeSetup(link) }
    val found = remember(model.version, link, query) { model.core.codeLogins(link, query) }
    Screen(t("Add a one-time code"), onBack = { model.pop() }, close = true) { m ->
        LazyColumn(m.imePadding().fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 24.dp)) {
            item {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    val who = listOfNotNull(setup?.issuer, setup?.account).filter { it.isNotEmpty() }.joinToString(" · ")
                    if (who.isNotEmpty()) Text(who, color = P.fg, style = MaterialTheme.typography.titleMedium.copy(textDirection = TextDirection.Content))
                    Text(t("Choose a login to add it to, then save."), color = P.muted)
                    SecondaryButton(t("New login"), { model.addCode(link, null) }, icon = Icons.Rounded.Add)
                    Field(t("Search logins"), query, { query = it })
                    if (found.isEmpty() && query.isNotEmpty()) Text(t("No matches"), color = P.muted)
                }
            }
            items(found, key = { it.ref.key }) { s -> ItemRow(s, vault = true) { model.addCode(link, s.ref) } }
        }
    }
}

/** The vaults a selection can move to: ones you can write to, in any account, but not one they're all in already. */
private fun moveTargets(model: Model, refs: List<ItemRef>) =
    model.vaults.filter { v -> v.role != null && v.role != Role.READER && !refs.all { it.vault == v.id } }

/** A row of the list: while selecting many, a tap adds or removes it. */
@Composable
private fun ListRow(s: ItemSummary, open: ItemRef?) {
    val model = LocalContext.current.model
    if (!model.selecting) return ItemRow(s, selected = s.ref == open)
    val on = s.ref in model.picked
    ItemRow(s, selected = on, checked = on) { model.picked = if (on) model.picked - s.ref else model.picked + s.ref }
}

/** A tag's list offers *Rename tag…* and *Remove tag…* (UI.md "Home"): on every item with it, in the vaults you can edit. */
@Composable
private fun TagMenu(tag: String) {
    val model = LocalContext.current.model
    var open by remember { mutableStateOf(false) }
    // The name typed for Rename tag, or null; whether Remove tag is asking.
    var name by remember { mutableStateOf<String?>(null) }
    var removing by remember { mutableStateOf(false) }
    val busy = "retag" in model.running
    Box {
        IconButton(onClick = { open = true }) { Icon(Icons.Rounded.MoreVert, t("More actions"), tint = P.muted) }
        DropdownMenu(open, { open = false }) {
            DropdownMenuItem({ Text(t("Rename tag…")) }, { open = false; name = tag }, enabled = !busy)
            DropdownMenuItem({ Text(t("Remove tag…"), color = P.danger) }, { open = false; removing = true }, enabled = !busy)
        }
    }
    name?.let { n ->
        val to = n.trim()
        AlertDialog(
            onDismissRequest = { name = null },
            title = { Text(t("Rename tag")) },
            text = { Field(t("Name"), n, { name = it }) },
            confirmButton = { TextButton(onClick = { name = null; model.retag(tag, to) }, enabled = to.isNotEmpty() && to != tag) { Text(t("Rename")) } },
            dismissButton = { TextButton(onClick = { name = null }) { Text(t("Cancel")) } },
        )
    }
    if (removing) AlertDialog(
        onDismissRequest = { removing = false },
        title = { Text(t("Remove the tag “{tag}”?", "tag" to tag)) },
        text = { Text(t("It comes off every item that has it. Each item keeps its earlier version in its history.")) },
        confirmButton = { TextButton(onClick = { removing = false; model.retag(tag, null) }) { Text(t("Remove tag"), color = P.danger) } },
        dismissButton = { TextButton(onClick = { removing = false }) { Text(t("Cancel")) } },
    )
}

private val TRASH_NOTE get() = t("Deleted items stay here for 30 days, then they're deleted for good.")

/** The vault picker: All items, Favorites, each kind, each account over its vaults, *New vault* and *People*, the tags, Archive, Recently Deleted. Kinds
 *  and tags count what's outside Archive. */
@Composable
private fun VaultMenu(modifier: Modifier = Modifier) {
    val model = LocalContext.current.model
    var open by remember { mutableStateOf(false) }
    var creating by remember { mutableStateOf<String?>(null) }
    val title = when (val f = model.filter) {
        Filter.All -> t("All items")
        Filter.Favorites -> t("Favorites")
        Filter.Nearby -> t("Nearby")
        Filter.Archive -> t("Archive")
        Filter.Trash -> t("Recently Deleted")
        is Filter.Vault -> model.vault(f.account, f.id)?.name?.let(::vaultName) ?: t("Vault")
        is Filter.Kind -> kindPlural(f.id)
        is Filter.Tag -> f.name
    }
    Box(modifier) {
        Row(
            Modifier.clip(RoundedCornerShape(8.dp)).clickable { open = true }.padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, style = MaterialTheme.typography.titleLarge.copy(textDirection = TextDirection.Content), fontWeight = FontWeight.SemiBold, color = P.fg, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            Icon(Icons.Rounded.ExpandMore, t("Choose vault"), tint = P.muted)
        }
        DropdownMenu(open, { open = false }) {
            fun pick(f: Filter) { model.choose(f); open = false }
            DropdownMenuItem({ Text(t("All items")) }, { pick(Filter.All) }, leadingIcon = { Icon(Icons.Rounded.Key, null) })
            DropdownMenuItem({ Text(t("Favorites")) }, { pick(Filter.Favorites) }, leadingIcon = { Icon(Icons.Rounded.Star, null) })
            if (model.hasPlaces) DropdownMenuItem({ Text(t("Nearby")) }, { pick(Filter.Nearby) }, leadingIcon = { Icon(Icons.Rounded.NearMe, null) })
            var categories by remember { mutableStateOf(model.vault.categoriesOpen) }
            // A heading that folds the rows under it, and says whether they show.
            @Composable
            fun Folding(name: String, icon: ImageVector, shown: Boolean, onClick: () -> Unit) = DropdownMenuItem(
                { Text(name) }, onClick, leadingIcon = { Icon(icon, null) },
                trailingIcon = { Icon(if (shown) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore, if (shown) t("Expanded") else t("Collapsed"), tint = P.muted) },
            )
            if (model.kinds.isNotEmpty()) Folding(t("Categories"), Icons.Rounded.Category, categories) { categories = !categories; model.vault.categoriesOpen = categories }
            if (categories) model.kinds.forEach { (k, n) ->
                DropdownMenuItem({ Text(kindPlural(k)) }, { pick(Filter.Kind(k)) }, Modifier.padding(start = 16.dp), leadingIcon = { Icon(kindIcon(k, model.ownIcons[k].orEmpty()), null) }, trailingIcon = { Text("$n", color = P.muted) })
            }
            var folded by remember { mutableStateOf(model.vault.accountsFolded) }
            model.known.forEach { a ->
                val locked = model.account(a.id) == null
                fun go(r: Route) { model.open(r); open = false }
                // What reads the same under each account names it to TalkBack when there are several.
                fun named(label: String) = if (model.known.size > 1) Modifier.semantics { contentDescription = "$label, ${a.name}" } else Modifier
                HorizontalDivider()
                val shown = a.id !in folded
                Row(verticalAlignment = Alignment.CenterVertically) {
                    // The arrow, a button of its own, folds what's under the account; a locked one's Unlock always shows.
                    if (!locked) IconButton(
                        { folded = if (shown) folded + a.id else folded - a.id; model.vault.accountsFolded = folded },
                        Modifier.semantics {
                            contentDescription = "${t("Vaults")}, ${t("{name} on {host}", "name" to a.username, "host" to a.host)}"
                            stateDescription = if (shown) t("Expanded") else t("Collapsed")
                        },
                    ) { Icon(if (shown) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore, null, tint = P.muted) }
                    // The account opens its settings, where a locked one unlocks. As wide as the menu's other rows, with the arrow.
                    DropdownMenuItem(
                        {
                            Column {
                                Text(a.username, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(if (locked) "${a.host} · ${t("Locked")}" else a.host, color = P.muted, style = MaterialTheme.typography.bodySmall.copy(textDirection = TextDirection.ContentOrLtr), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        },
                        { go(Route.Account(a.id)) }, Modifier.weight(1f).widthIn(max = if (locked) 280.dp else 232.dp),
                        trailingIcon = { Icon(Icons.Rounded.Settings, t("Account settings"), tint = P.muted) },
                        contentPadding = PaddingValues(start = if (locked) 48.dp else 0.dp, end = 12.dp),
                    )
                }
                if (locked) {
                    DropdownMenuItem({ Text(t("Unlock")) }, { go(Route.Account(a.id)) }, named(t("Unlock")), leadingIcon = { Icon(Icons.Rounded.LockOpen, null) })
                    return@forEach
                }
                if (!shown) return@forEach
                model.vaults.filter { it.accountId == a.id }.forEach { v ->
                    DropdownMenuItem(
                        { Text(vaultName(v.name)) }, { pick(Filter.Vault(v.accountId, v.id)) },
                        leadingIcon = { Icon(if (v.members.size > 1) Icons.Rounded.Group else Icons.Rounded.Lock, null) },
                        trailingIcon = { Text("${v.itemCount}", color = P.muted) },
                    )
                }
                DropdownMenuItem({ Text(t("New vault")) }, { creating = a.id; open = false }, named(t("New vault")), leadingIcon = { Icon(Icons.Rounded.Add, null) })
                DropdownMenuItem({ Text(t("People")) }, { go(Route.People(a.id)) }, named(t("People")), leadingIcon = { Icon(Icons.Rounded.People, null) })
            }
            if (model.tags.isNotEmpty()) {
                HorizontalDivider()
                var tags by remember { mutableStateOf(!model.vault.tagsFolded) }
                Folding(t("Tags"), Icons.Rounded.Sell, tags) { tags = !tags; model.vault.tagsFolded = !tags }
                if (tags) model.tags.forEach { (tag, n) ->
                    DropdownMenuItem(
                        { Text(tag, style = LocalTextStyle.current.copy(textDirection = TextDirection.Content)) }, { pick(Filter.Tag(tag)) }, Modifier.padding(start = 16.dp),
                        leadingIcon = { Icon(Icons.Rounded.Sell, null) }, trailingIcon = { Text("$n", color = P.muted) },
                    )
                }
            }
            HorizontalDivider()
            DropdownMenuItem({ Text(t("Archive")) }, { pick(Filter.Archive) }, leadingIcon = { Icon(Icons.Rounded.Archive, null) })
            DropdownMenuItem({ Text(t("Recently Deleted")) }, { pick(Filter.Trash) }, leadingIcon = { Icon(Icons.Rounded.Delete, null) })
        }
    }
    creating?.let { a -> NewVaultDialog(a, { creating = null }) { model.choose(Filter.Vault(a, it)) } }
}

/** The kinds of item there are, as chips over the list they narrow (UI.md "Home" → Categories at the top). */
@Composable
private fun KindChips() {
    val model = LocalContext.current.model
    val chips = listOf<Filter>(Filter.All) + model.kinds.map { Filter.Kind(it.first) }
    val at = chips.indexOf(model.filter)
    val state = rememberLazyListState()
    // The one shown stays in view, whoever picked it (the vault menu, a link), with a bit of the one before it.
    val peek = with(LocalDensity.current) { 32.dp.roundToPx() }
    LaunchedEffect(at) {
        val row = snapshotFlow { state.layoutInfo }.first { it.totalItemsCount > 0 }
        if (row.visibleItemsInfo.none { it.index == at && it.offset >= row.viewportStartOffset && it.offset + it.size <= row.viewportEndOffset }) state.animateScrollToItem(at, -peek)
    }
    LazyRow(Modifier.fillMaxWidth().selectableGroup(), state, contentPadding = PaddingValues(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        itemsIndexed(chips, key = { _, f -> (f as? Filter.Kind)?.id ?: "" }) { i, f ->
            FilterChip(
                i == at, { model.choose(f) },
                // Someone's own kind has the name they gave it, however long.
                { Text(if (f is Filter.Kind) kindPlural(f.id) else t("All items"), Modifier.widthIn(max = 240.dp), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                // One of several, not a check box of its own.
                Modifier.semantics { role = androidx.compose.ui.semantics.Role.RadioButton },
                colors = FilterChipDefaults.filterChipColors(labelColor = P.fg, selectedContainerColor = P.accent, selectedLabelColor = P.accentFg),
            )
        }
    }
}

@Composable
private fun SearchField() {
    val model = LocalContext.current.model
    TextField(
        value = model.query, onValueChange = { model.query = it; model.requery() },
        placeholder = { Text(t("Search")) }, singleLine = true,
        leadingIcon = { Icon(Icons.Rounded.Search, null, tint = P.muted) },
        trailingIcon = { if (model.query.isNotEmpty()) IconButton(onClick = { model.query = ""; model.requery() }) { Icon(Icons.Rounded.Close, t("Clear search"), tint = P.muted) } },
        shape = RoundedCornerShape(10.dp),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = P.surface, unfocusedContainerColor = P.surface,
            focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent,
        ),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

/** An item's secondary line where items of any vault are: with its vault, when there are several. */
fun Model.secondary(s: ItemSummary) =
    if (accounts.size > 1 || vaults.size > 1) listOf(s.subtitle, s.vaultName.ifEmpty { null }?.let(::vaultName).orEmpty()).filter { it.isNotEmpty() }.joinToString(" · ") else s.subtitle

/**
 * A row: monogram, title, secondary line. Tap opens it; long-press shows the quick actions; swiping right copies
 * the password, swiping left adds to or removes from Favorites. With [onClick], a tap does that instead, with no
 * swipes or quick actions; [checked] shows a check box (selecting many); [vault] names its vault whatever list is open.
 */
@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
@Composable
fun ItemRow(s: ItemSummary, selected: Boolean = false, checked: Boolean? = null, vault: Boolean = false, onClick: (() -> Unit)? = null) {
    val model = LocalContext.current.model
    var menu by remember { mutableStateOf(false) }
    val secondary = if (model.filter == Filter.Nearby) listOfNotNull(model.distances[s.ref]?.let(::distanceText), s.subtitle.ifEmpty { null }).joinToString(" · ") else if (model.filter is Filter.Vault && !vault) s.subtitle else model.secondary(s)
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
                    .semantics {
                        customActions = actions
                        // Selecting many: a check box, which a tap toggles.
                        if (checked != null) { role = androidx.compose.ui.semantics.Role.Checkbox; toggleableState = ToggleableState(checked) } else if (selected) this.selected = true
                    }
                    .heightIn(min = 60.dp).padding(horizontal = 16.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                // Its state is the row's (selected), which a tap toggles.
                if (checked != null) Checkbox(checked, onCheckedChange = null)
                ItemTile(s.title, s.brand, s.accountId, s.iconHost)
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

/** New item: a grid of kinds, Login first, then the vaults' own templates. [onPick] gets the empty item. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun KindPicker(onDismiss: () -> Unit, onPick: (ItemData) -> Unit) {
    val model = LocalContext.current.model
    val own = OwnTemplate.all(model.vaults)
    var deleting by remember { mutableStateOf<OwnTemplate?>(null) }
    val whole: LazyGridItemSpanScope.() -> GridItemSpan = { GridItemSpan(maxLineSpan) }
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = P.bg, sheetState = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Text(t("New item"), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, color = P.fg, modifier = Modifier.padding(horizontal = 24.dp))
        LazyVerticalGrid(GridCells.Adaptive(96.dp), Modifier.navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            items(itemKinds(), key = { it.id }) { k -> KindTile(kindIcon(k.id), t(k.name), first = k.id == "login") { onPick(itemTemplate(k.id)) } }
            if (own.isNotEmpty()) item(key = "own", span = whole) {
                Text(t("Your templates"), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold, color = P.fg, modifier = Modifier.padding(start = 8.dp, top = 12.dp).semantics { heading() })
            }
            items(own, key = { it.vault.id + it.t.id }) { o ->
                Box {
                    KindTile(kindIcon(o.t.kind, o.t.icon), o.t.name, vaultName(o.vault.name)) { onPick(itemFromTemplate(o.t)) }
                    if (o.canEdit) Box(Modifier.align(Alignment.TopEnd)) {
                        var open by remember { mutableStateOf(false) }
                        IconButton({ open = true }, Modifier.size(36.dp)) { Icon(Icons.Rounded.MoreVert, t("Options for {name}", "name" to o.t.name), tint = P.muted, modifier = Modifier.size(18.dp)) }
                        DropdownMenu(open, { open = false }) {
                            DropdownMenuItem({ Text(t("Edit")) }, { open = false; onDismiss(); model.push(Route.Template(o.vault.accountId to o.vault.id, o.t, fresh = false)) })
                            DropdownMenuItem({ Text(t("Delete"), color = P.danger) }, { open = false; deleting = o })
                        }
                    }
                }
            }
            item(key = "new", span = whole) {
                TextButton(onClick = {
                    onDismiss()
                    model.newTemplate(TemplateData(newItemId(), "", "", "", emptyList()))
                }) { Icon(Icons.Rounded.Add, null); Spacer(Modifier.width(6.dp)); Text(t("New template")) }
            }
        }
    }
    deleting?.let { o ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text(t("Delete the template {name}?", "name" to o.t.name)) },
            text = { Text(if (o.vault.members.size > 1) t("Everyone in {vault} loses it. Items made from it stay as they are.", "vault" to vaultName(o.vault.name)) else t("Items made from it stay as they are.")) },
            confirmButton = { TextButton(onClick = { deleting = null; model.deleteTemplate(o) }) { Text(t("Delete"), color = P.danger) } },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text(t("Cancel")) } },
        )
    }
}

@Composable
private fun KindTile(icon: ImageVector, name: String, vault: String? = null, first: Boolean = false, onPick: () -> Unit) = Column(
    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(if (first) P.code else P.surface).clickable(onClick = onPick).padding(vertical = 14.dp, horizontal = 6.dp),
    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
) {
    Icon(icon, null, tint = P.accent)
    Text(name, color = P.fg, style = MaterialTheme.typography.labelMedium, textAlign = TextAlign.Center, maxLines = 2, overflow = TextOverflow.Ellipsis)
    if (vault != null) Text(vault, color = P.muted, style = MaterialTheme.typography.labelSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
}
