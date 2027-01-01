using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using uniffi.plaintext_ffi;
using Windows.Foundation;
using Windows.System;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// The vaults, in three panes when the window is wide (sidebar; list; detail), two when it's medium (the sidebar becomes
/// a menu over the list) and one when it's narrow (the detail covers the list, with Back). UI.md "Home": the desktop
/// sidebar, one item always selected beside the list, typing goes to the search, and the list's edge drags.
/// </summary>
sealed class HomeScreen : IScreen
{
    readonly Model model;
    readonly Grid view = new();
    readonly Border sidebar = new() { Width = 248, Padding = new Thickness(8, 12, 8, 12) };
    readonly Grid listPane = new();
    readonly Border detailPane = new();
    readonly ResizeEdge edge = new() { Width = 8, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 0, -4, 0) };
    readonly ListView sideList = new() { SelectionMode = ListViewSelectionMode.Single };
    readonly ListView list = new() { SelectionMode = ListViewSelectionMode.Extended, CanDragItems = true, Padding = new Thickness(0, 0, 0, 24) };
    readonly AutoSuggestBox search = new() { PlaceholderText = L("Search"), QueryIcon = new SymbolIcon(Symbol.Find), Margin = new Thickness(12, 4, 12, 8) };
    readonly TextBlock listTitle = T(L("All items"), 20, semibold: true, wrap: false);
    readonly DropDownButton vaultMenu = new() { Visibility = Visibility.Collapsed };
    readonly Button vaultMore = Icon(Symbol.More, L("Vault actions"), () => { });
    readonly Border syncHost = new() { Margin = new Thickness(12, 0, 12, 8) };
    readonly Border setupHost = new();
    readonly Border listHost = new();
    readonly Button import;
    /// <summary>With several items selected while list and item are one page at a time: how many, and what to do with them.</summary>
    readonly Border manyBar = new() { Padding = new Thickness(16, 8, 8, 12), Visibility = Visibility.Collapsed };

    enum Pane { None, Item, Edit, Settings, Watchtower, Inbox, Sharing, Agents, Many }
    Pane pane;
    ItemRef? selected;
    /// <summary>The item shown was picked by the list itself, not a person: a window narrowed to one pane drops it.</summary>
    bool auto;
    /// <summary>The search changed: the next draw selects its top match.</summary>
    bool wantTop;
    /// <summary>Another list was picked: the next draw selects its item, unless the one open is in it too.</summary>
    bool wantPick;
    /// <summary>Several items selected (UI.md "Selecting many"), in the list's order; empty with one or none.</summary>
    List<ItemRef> picked = [];
    /// <summary>The items being dragged from the list, and what the pointer carries (a title, or how many).</summary>
    List<ItemRef>? dragged;
    string draggedCaption = "";
    Editor? editor;
    SettingsPage? settings;
    InboxPage? inbox;
    SharingPage? sharing;
    /// <summary>The vault whose people Vaults and sharing opens on, or null for all of them.</summary>
    (string Account, string Id)? peopleOf;
    /// <summary>Over a vault's list: who's in it, and the button to them.</summary>
    readonly Border peopleBar = new();
    AgentsPage? agents;
    /// <summary>What Settings opens on.</summary>
    AccountRow? settingsOn;
    ItemDetail? detail;
    /// <summary>Watchtower's page as last drawn, and the list an item's note opened it at.</summary>
    ScrollViewer? watchtower;
    Finding? watchAt;
    /// <summary>The item's earlier version open in its place, by when it was saved (a sync can move its index).</summary>
    (ItemRef Item, ulong At)? openVersion;
    /// <summary>The version just closed, whose History row takes the keyboard back; and whether one was just opened.</summary>
    (ItemRef Item, ulong At)? closedVersion;
    bool versionOpened;
    int shownVersion = -1;
    bool shownDark = P.Dark;
    bool narrow, wide;
    bool updatingList;
    string? sidebarDrawn, emptyDrawn;
    readonly Border update = new(); // the sidebar's row for a newer version
    /// <summary>The list's width while its edge is dragged, before it's saved.</summary>
    double? liveWidth;
    double? dragFrom;
    double dragWidth;
    readonly DispatcherTimer saveLast = new() { Interval = TimeSpan.FromSeconds(1) };

    public HomeScreen(Model model)
    {
        this.model = model;
        view.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        view.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        view.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Grid.SetColumn(listPane, 1);
        Grid.SetColumn(detailPane, 2);
        Grid.SetColumn(edge, 1);
        view.Children.Add(sidebar);
        view.Children.Add(listPane);
        view.Children.Add(detailPane);
        view.Children.Add(edge);
        sidebar.Background = P.Surface;
        listPane.Background = P.Bg;
        detailPane.Background = P.Bg;
        listPane.BorderBrush = P.Line;
        listPane.BorderThickness = new Thickness(1, 0, 1, 0);

        // The list: title (or the vault menu) with Import and New item, search, Syncing…, Getting started, items.
        import = Icon(Symbol.Import, L("Import…"), Import);
        var add = Icon(Symbol.Add, Lf("New item ({keys})", ("keys", "Ctrl+N")), () => PickKind(), P.Accent);
        foreach (var h in new[] { GridLength.Auto, GridLength.Auto, GridLength.Auto, GridLength.Auto, GridLength.Auto, new GridLength(1, GridUnitType.Star), GridLength.Auto })
            listPane.RowDefinitions.Add(new RowDefinition { Height = h });
        var header = Spread(Row(8, vaultMenu, listTitle).Also(r => r.VerticalAlignment = VerticalAlignment.Center), vaultMore, import, add);
        header.Margin = new Thickness(16, 12, 8, 0);
        listPane.Children.Add(header);
        Grid.SetRow(search, 1);
        listPane.Children.Add(search);
        Grid.SetRow(peopleBar, 2);
        listPane.Children.Add(peopleBar);
        Grid.SetRow(syncHost, 3);
        listPane.Children.Add(syncHost);
        Grid.SetRow(setupHost, 4);
        listPane.Children.Add(setupHost);
        Grid.SetRow(listHost, 5);
        listPane.Children.Add(listHost);
        Grid.SetRow(manyBar, 6);
        manyBar.BorderBrush = P.Line;
        manyBar.BorderThickness = new Thickness(0, 1, 0, 0);
        listPane.Children.Add(manyBar);
        AutomationProperties.SetName(search, L("Search"));
        AutomationProperties.SetName(list, L("Items"));
        AutomationProperties.SetName(sideList, L("Vaults"));
        // Ctrl+A in the search selects the matches (the list's), not the text typed: on its text box, which takes
        // Ctrl+A for itself before the search box hears it.
        search.Loaded += (_, _) =>
        {
            if (Descendants(search).OfType<TextBox>().FirstOrDefault() is not { } box) return;
            // Its text box's own event: the search box's waits 150 ms after each key, for suggestions a server sends.
            box.TextChanged += (_, _) => { if (box.Text != model.Query) { wantTop = true; model.SetQuery(box.Text); } };
            box.AddHandler(UIElement.PreviewKeyDownEvent, new KeyEventHandler((_, e) =>
            {
                if (e.Key == VirtualKey.A && Down(VirtualKey.Control) && !Down(VirtualKey.Shift) && !Down(VirtualKey.Menu) && SelectAll()) e.Handled = true;
                // Escape: back from an earlier version, else to one item when there are several, else the search is cleared.
                // Before the search box hears it, which would put back the text typed before a clear.
                if (e.Key == VirtualKey.Escape)
                {
                    if (VersionOpen) CloseVersion();
                    else if (pane == Pane.Many && picked.Count > 1) ToOne();
                    else if (search.Text.Length > 0) SetSearch("");
                    else return; // nothing here: the window's Escape (the editor's Cancel) has it
                    e.Handled = true;
                }
            }), true);
        };
        search.KeyDown += (_, e) => { if (e.Key == VirtualKey.Down && list.Items.Count > 0) { list.Focus(FocusState.Keyboard); e.Handled = true; } };
        // Near the end of the rows drawn, the next ones; the list's own Ctrl+A selects them all.
        // (Once: the list is loaded again each time it comes back in place of an empty list's note.)
        ScrollViewer? scroller = null;
        list.Loaded += (_, _) =>
        {
            if (scroller != null || FindChild<ScrollViewer>(list) is not { } sv) return;
            scroller = sv;
            sv.ViewChanged += (_, _) => { if (sv.VerticalOffset + 2 * sv.ViewportHeight >= sv.ExtentHeight) MoreRows(); };
        };
        list.AddHandler(UIElement.PreviewKeyDownEvent, new KeyEventHandler((_, e) => { if (e.Key == VirtualKey.A && Down(VirtualKey.Control)) MoreRows(int.MaxValue); }), true);
        list.SelectionChanged += (_, e) =>
        {
            if (updatingList) return;
            // Headings and notes aren't items: a range or Ctrl+A leaves them out.
            var notItems = list.Items.OfType<ListViewItem>().Where(i => i.IsSelected && i.Tag is not ItemSummary).ToList();
            if (notItems.Count > 0) Quietly(() => notItems.ForEach(i => i.IsSelected = false));
            // In the list's order. The list may hand over a row or its content (the SwipeControl).
            var chosen = list.SelectedItems.ToHashSet();
            var refs = list.Items.OfType<ListViewItem>().Where(i => i.Tag is ItemSummary && (i.IsSelected || chosen.Contains(i) || chosen.Contains(i.Content)))
                .Select(i => Ref((ItemSummary)i.Tag)).ToList();
            if (refs.Count > 1) PickMany(refs);
            // One page at a time, a click opens the item, but Ctrl or Shift is picking items: the list stays.
            else if (refs.Count == 1 && narrow && (Down(VirtualKey.Control) || Down(VirtualKey.Shift)))
            {
                selected = refs[0];
                pane = Pane.None;
                ShowPane();
                Layout(view.ActualWidth);
            }
            else if (refs.Count == 1) Open(refs[0]);
            // The last one Ctrl+clicked off, one page at a time: nothing stays selected for Ctrl+C to copy unseen.
            else if (narrow && pane == Pane.None) selected = null;
            // Unselecting the only one (Ctrl+click) selects it again while it shows beside the list (UI.md "Desktop selection").
            else if (!narrow && pane == Pane.Item && selected != null) Reselect();
        };
        // Dragged onto a vault in the sidebar: the item, or the selection when it's part of it. Recently Deleted's don't drag.
        list.DragItemsStarting += (_, e) =>
        {
            // The list hands over each row's content (its SwipeControl), which carries the item too.
            var items = e.Items.OfType<FrameworkElement>().Select(i => i.Tag).OfType<ItemSummary>().ToList();
            if (items.Count == 0 || model.Filter is Filter.Trash) { e.Cancel = true; return; }
            dragged = items.Select(Ref).ToList();
            draggedCaption = items.Count == 1 ? Text.Untitled(items[0].Title) : Lf("{n} items", ("n", items.Count));
            e.Data.RequestedOperation = Windows.ApplicationModel.DataTransfer.DataPackageOperation.Move;
            e.Data.Properties[DragMark] = true;
        };
        list.DragItemsCompleted += (_, _) => dragged = null;
        sideList.SelectionChanged += (_, _) =>
        {
            if (updatingList || sideList.SelectedItem is not ListViewItem item) return;
            // Categories, an account and what it does aren't lists: the one shown stays selected.
            if (item.Tag is FoldRow or AccountRow { Part: not AccountPart.People }) { SelectSidebar(); return; }
            if (item.Tag is Filter f) GoTo(f);
            else if (item.Tag is AccountRow people) Go(people);
            else if (item.Tag is Pane p) { if (p == Pane.Watchtower) ShowWatchtower(); else Show(p); }
        };
        // Typing in the lists, outside a field, goes to the search.
        // Also when a list row took the key first (ListView's own type-ahead).
        view.AddHandler(UIElement.CharacterReceivedEvent, new TypedEventHandler<UIElement, CharacterReceivedRoutedEventArgs>((_, e) =>
        {
            if (Environment.TickCount64 - shortcutAt < 250 || char.IsControl(e.Character) || char.IsWhiteSpace(e.Character) || pane is not (Pane.None or Pane.Item or Pane.Many) || InTextField()
                || view.XamlRoot == null || Microsoft.UI.Xaml.Media.VisualTreeHelper.GetOpenPopupsForXamlRoot(view.XamlRoot).Count > 0) return;
            if (narrow && pane == Pane.Item) Close();
            SetSearch(search.Text + e.Character);
            e.Handled = true;
        }), true);
        // The edge between list and item drags, and the width is remembered on this PC (UI.md "List width").
        ToolTipService.SetToolTip(edge, L("Drag to resize the list"));
        AutomationProperties.SetName(edge, L("Drag to resize the list"));
        edge.PointerPressed += (_, e) =>
        {
            if (!edge.CapturePointer(e.Pointer)) return;
            dragFrom = e.GetCurrentPoint(view).Position.X;
            dragWidth = listPane.ActualWidth;
            e.Handled = true;
        };
        // Measured in the window's own coordinates, which mirror right to left, so a drag toward the item widens the list either way.
        edge.PointerMoved += (_, e) =>
        {
            if (dragFrom is not double from) return;
            var dx = e.GetCurrentPoint(view).Position.X - from;
            if (liveWidth == null && Math.Abs(dx) < 3) return; // a click that slips a pixel isn't a drag
            liveWidth = Model.ListWidth(Math.Max(dragWidth + dx, ListMin), Panes, ListMin, ListDefault);
            listPane.Width = liveWidth.Value;
        };
        edge.PointerReleased += (_, e) => { edge.ReleasePointerCapture(e.Pointer); EndDrag(); };
        edge.PointerCaptureLost += (_, _) => EndDrag();
        saveLast.Tick += (_, _) =>
        {
            saveLast.Stop();
            if (selected != null && model.Store.LastItem != selected.Key) try { model.Store.LastItem = selected.Key; } catch (Exception) { } // only a convenience
        };
        view.SizeChanged += (_, e) => Layout(e.NewSize.Width);
        view.Loaded += (_, _) => search.Focus(FocusState.Programmatic);
        view.Unloaded += (_, _) => saveLast.Stop();
        Refresh();
    }

    public UIElement View => view;

    const double ListMin = 300, ListDefault = 420;
    /// <summary>The list's and the item's width together.</summary>
    double Panes => view.ActualWidth - (wide ? sidebar.Width : 0);

    void EndDrag()
    {
        dragFrom = null;
        if (liveWidth is not double w) return; // a click on the edge keeps the width as it was
        liveWidth = null;
        try { model.Store.ListWidth = Math.Round(w); } catch (Exception) { } // only a convenience
    }

    /// <summary>A list with nothing in it, and no search, takes the list's and the item's place (UI.md "No empty item pane").</summary>
    bool Spans => model.Items.Length == 0 && model.Query.Length == 0 && (pane == Pane.None || (pane == Pane.Item && auto));

    void Layout(double width)
    {
        var was = narrow;
        narrow = width < 720;
        wide = width >= 1080;
        // Folded into one pane: an item the list picked by itself would cover the list, so it goes.
        if (narrow && !was && auto && pane == Pane.Item) { selected = null; pane = Pane.None; auto = false; SelectRow(null); }
        sidebar.Visibility = wide ? Visibility.Visible : Visibility.Collapsed;
        vaultMenu.Visibility = wide ? Visibility.Collapsed : Visibility.Visible;
        listTitle.Visibility = wide ? Visibility.Visible : Visibility.Collapsed;
        // Several selected while one page shows at a time: the list stays, with the bar under it.
        var detailOpen = pane is not (Pane.None or Pane.Many);
        manyBar.Visibility = narrow && pane == Pane.Many ? Visibility.Visible : Visibility.Collapsed;
        var span = Spans;
        listPane.Width = narrow || span ? double.NaN : Model.ListWidth(liveWidth ?? model.Store.ListWidth, Panes, ListMin, ListDefault);
        listPane.Visibility = narrow && detailOpen && !span ? Visibility.Collapsed : Visibility.Visible;
        detailPane.Visibility = (narrow && !detailOpen) || span ? Visibility.Collapsed : Visibility.Visible;
        edge.Visibility = narrow || span ? Visibility.Collapsed : Visibility.Visible;
        Grid.SetColumnSpan(listPane, narrow || span ? 2 : 1);
        if (narrow) Grid.SetColumn(detailPane, 1); else Grid.SetColumn(detailPane, 2);
        Grid.SetColumnSpan(detailPane, narrow ? 2 : 1);
        // An item opened from the list hides it in a narrow window, and comes back to it: it still counts as shown.
        model.ShowList(listPane.Visibility == Visibility.Visible || pane is Pane.Item or Pane.Edit);
        // Back appears in narrow windows. Not on every resize: that would take a page down and up again (an account page
        // reading its devices, the camera on the sign-in step).
        // Widened with an item picked but not opened (Ctrl+click one page at a time): it shows beside the list.
        if (was && !narrow && pane == Pane.None && selected != null) pane = Pane.Item;
        if (narrow != was || detailPane.Child == null) ShowPane();
        // Widened to two panes: one item is selected again.
        if (was && !narrow) BuildList();
    }

    /// <summary>Back, in a narrow window, to the list.</summary>
    Button? BackButton() => narrow ? Icon(BackSymbol, L("Back"), () => Close()) : null;

    public void Refresh()
    {
        Sidebar();
        BuildVaultMenu();
        listTitle.Text = FilterName(model.Filter);
        vaultMore.Flyout = model.Filter switch
        {
            Filter.Vault fv when model.Vault(fv.Account, fv.Id) is { } shownVault => Dialogs.VaultActions(model, () => view.XamlRoot, shownVault),
            Filter.Tag ft => Dialogs.TagActions(model, () => view.XamlRoot, ft.Name),
            _ => null,
        };
        vaultMore.Visibility = vaultMore.Flyout != null ? Visibility.Visible : Visibility.Collapsed;
        // Import goes into the vault in view when you can write to it (the dialog starts on it).
        var into = model.Filter is Filter.Vault iv && model.CanWrite(iv.Account, iv.Id) ? Lf("Import into {name}…", ("name", FilterName(iv))) : L("Import…");
        ToolTipService.SetToolTip(import, into);
        AutomationProperties.SetName(import, into);
        AutomationProperties.SetName(vaultMore, model.Filter is Filter.Tag ? L("More") : L("Vault actions"));
        ToolTipService.SetToolTip(vaultMore, model.Filter is Filter.Tag ? L("More") : L("Vault actions"));
        // In one vault: who's in it, and Share (or Members), which opens its people.
        peopleBar.Child = model.Filter is Filter.Vault pv && model.Vault(pv.Account, pv.Id) is { } peopled ? PeopleBar(peopled) : null;
        // A sync asked for by hand (F5, Ctrl+R, Sync now) says so over a thin bar; the one that runs by itself doesn't.
        if (model.SyncingAsked != syncHost.Child is not null) syncHost.Child = model.SyncingAsked ? Progress(L("Syncing…"), since: model.SyncStarted) : null;
        // The query typed elsewhere (Quick Access's Open, a lock) shows in the box.
        if (search.Text != model.Query) search.Text = model.Query;
        BuildList();
        // A light/dark switch redraws the open item too (its monogram's colors are made for the theme).
        if (model.Version != shownVersion || shownDark != P.Dark)
        {
            shownVersion = model.Version;
            shownDark = P.Dark;
            // An item of a vault that's gone (left, or its account signed out) closes with it.
            if (pane == Pane.Item && selected != null && model.Vault(selected.Account, selected.Vault) == null) { selected = null; pane = Pane.None; ShowPane(); }
            // An open item is drawn again from Rust; one that's gone closes. The editor keeps what's typed.
            if (pane is Pane.Item or Pane.Watchtower or Pane.Many) ShowPane();
        }
        // A search that finds nothing says so in the item pane.
        if (pane == Pane.None && EmptyKey() != emptyDrawn) ShowPane();
        Layout(view.ActualWidth);
        if (pane == Pane.Settings) settings?.Refresh();
        if (pane == Pane.Inbox) inbox?.Refresh();
        if (pane == Pane.Sharing) sharing?.Refresh();
        if (pane == Pane.Agents) agents?.Refresh();
    }

    UIElement PeopleBar(VaultInfo v)
    {
        var share = SharingPage.Shareable(v);
        return Spread(Muted(Lf("{n} members", ("n", v.Members.Length)) + " · " + Text.RoleName(v.Role)).Also(t => t.VerticalAlignment = VerticalAlignment.Center),
            Secondary(share ? L("Share") : L("Members"), () => ShowPeople(v.AccountId, v.Id), icon: share ? Symbol.AddFriend : Symbol.People))
            .Also(g => g.Margin = new Thickness(16, 8, 12, 0));
    }

    string FilterName(Filter f) => f switch
    {
        Filter.Favorites => L("Favorites"),
        Filter.Nearby => L("Nearby"),
        Filter.Archive => L("Archive"),
        Filter.Trash => L("Recently Deleted"),
        Filter.Vault v => model.Vault(v.Account, v.Id) is { } x ? Text.VaultName(x.Name) : L("Vault"),
        Filter.Kind k => KindPlural(k.Id),
        Filter.Tag t => t.Name,
        _ => L("All items"),
    };

    /// <summary>The sidebar's name for a kind of item.</summary>
    public static string KindPlural(string kind) => kind switch
    {
        "login" => Lookup(/* i18n */ "Logins"),
        "password" => Lookup(/* i18n */ "Passwords"),
        "note" => Lookup(/* i18n */ "Secure Notes"),
        "card" => Lookup(/* i18n */ "Payment Cards"),
        "identity" => Lookup(/* i18n */ "Identities"),
        "document" => Lookup(/* i18n */ "Documents"),
        "ssh_key" => Lookup(/* i18n */ "SSH Keys"),
        "api_credential" => Lookup(/* i18n */ "API Credentials"),
        "bank" => Lookup(/* i18n */ "Bank Accounts"),
        "database" => Lookup(/* i18n */ "Databases"),
        "server" => Lookup(/* i18n */ "Servers"),
        "wifi" => Lookup(/* i18n */ "Wi-Fi Networks"),
        "passport" => Lookup(/* i18n */ "Passports"),
        "driver_license" => Lookup(/* i18n */ "Driver Licenses"),
        "membership" => Lookup(/* i18n */ "Memberships"),
        "crypto_wallet" => Lookup(/* i18n */ "Crypto Wallets"),
        "software_license" => Lookup(/* i18n */ "Software Licenses"),
        // Someone's own kind, or one newer than this app: its name.
        _ => Text.KindName(kind),
    };

    /// <summary>
    /// The lists, as UI.md's desktop sidebar has them: All items, Favorites, each kind the vaults hold, each account over
    /// its vaults, *New vault* and *People* (or *Unlock*, locked), the tags. Archive and Recently Deleted come after the
    /// pages. The kinds go under Categories and the tags under Tags, which fold, as an account does (<see cref="Under"/>).
    /// </summary>
    IEnumerable<(object Opens, string Name, string Glyph, int? Count)> Filters()
    {
        yield return (new Filter.All(), L("All items"), "\uE8D7", null);
        yield return (new Filter.Favorites(), L("Favorites"), "\uE734", null);
        if (model.HasPlaces) yield return (new Filter.Nearby(), L("Nearby"), "\uE81D", null);
        if (model.Kinds.Length > 0) yield return (new FoldRow(CategoriesFold), L("Categories"), "\uE8A9", null);
        foreach (var (kind, n, icon) in model.Kinds) yield return (new Filter.Kind(kind), KindPlural(kind), KindGlyph(kind, icon), n);
        foreach (var a in model.Known)
        {
            var open = model.Account(a.Id) != null;
            yield return (new AccountRow(a.Id, AccountPart.Settings), Text.AccountLabel(a.Server, a.Username) + (open ? "" : " · " + L("Locked")), "\uE713", null);
            if (!open)
            {
                yield return (new AccountRow(a.Id, AccountPart.Unlock), L("Unlock"), "\uE785", null);
                continue;
            }
            foreach (var v in model.Vaults.Where(v => v.AccountId == a.Id))
                yield return (new Filter.Vault(v.AccountId, v.Id), Text.VaultName(v.Name), v.Members.Length > 1 ? "\uE716" : "\uE72E", (int)v.ItemCount);
            yield return (new AccountRow(a.Id, AccountPart.NewVault), L("New vault"), "\uE710", null);
            yield return (new AccountRow(a.Id, AccountPart.People), L("People"), "\uE716", null);
        }
        if (model.Tags.Length > 0)
        {
            yield return (new FoldRow(TagsFold), L("Tags"), "\uE8EC", null);
            foreach (var (tag, n) in model.Tags) yield return (new Filter.Tag(tag), tag, "\uE8EC", n);
        }
    }

    void Sidebar()
    {
        var unread = model.InboxCount;
        var watch = model.Watch.Length;
        var filters = Filters().ToList();
        // Drawn again only when the rows change: a selection alone keeps them (and the keyboard's place in them).
        var sig = string.Join("|", filters.Select(f => $"{f.Opens}{f.Name}{f.Count}")) + $"|{model.Store.CategoriesOpen}|{string.Join(",", model.Store.Folded)}|{unread}|{watch}|{P.Dark}";
        updatingList = true;
        if (sig != sidebarDrawn)
        {
            sidebarDrawn = sig;
            sideList.Items.Clear();
            void Add(object tag, string name, string glyph, int? count, Microsoft.UI.Xaml.Media.Brush? countColor = null, string? spoken = null)
            {
                var row = Spread(Row(12, Glyph(glyph, 16, P.Accent), T(name, 14, wrap: false)), count == null ? null : T(count.Value.ToString(), 12, countColor ?? P.Muted, semibold: countColor != null).Also(t => t.VerticalAlignment = VerticalAlignment.Center));
                var item = new ListViewItem { Content = row, Tag = tag, MinHeight = 40, HorizontalContentAlignment = HorizontalAlignment.Stretch };
                AutomationProperties.SetName(item, spoken ?? name);
                if (tag is Filter.Vault fv && model.Vault(fv.Account, fv.Id) is { } v)
                {
                    item.ContextFlyout = Dialogs.VaultActions(model, () => view.XamlRoot, v);
                    DropTarget(item, v);
                }
                // A right-click, a long press or the Menu key on a tag's row: rename or remove it everywhere.
                if (tag is Filter.Tag ft) item.ContextFlyout = Dialogs.TagActions(model, () => view.XamlRoot, ft.Name);
                sideList.Items.Add(item);
            }
            foreach (var (f, name, glyph, count) in filters)
            {
                if (Under(f) is { } part && !IsOpen(part)) continue;
                if (f is FoldRow fold) FoldHeading(fold, name, glyph);
                else if (f is AccountRow { Part: AccountPart.Settings } account) AccountHeading(account, name);
                else Add(f, name, glyph, count);
                if (f is Filter.Kind or Filter.Tag) ((ListViewItem)sideList.Items[^1]).Padding = new Thickness(28, 0, 12, 0);
                // The rows that say the same under each account name it to a screen reader.
                if (f is AccountRow { Part: not AccountPart.Settings } its && model.KnownAccount(its.Account) is { } known)
                {
                    var item = (ListViewItem)sideList.Items[^1];
                    AutomationProperties.SetName(item, $"{name}, {Text.AccountLabel(known.Server, known.Username)}");
                    if (its.Part != AccountPart.People) OnPress(item, () => Go(its)); // People opens as it's selected, as the pages do
                }
            }
            sideList.Items.Add(new ListViewItem { IsEnabled = false, IsTabStop = false, MinHeight = 12, Height = 12 });
            // Findings in the warning color (the Inbox's count is news, in the accent), named for what they count.
            Add(Pane.Watchtower, L("Watchtower"), "\uEA18", watch > 0 ? watch : null, P.Warn, watch > 0 ? $"{L("Watchtower")}, {Lf("{n} items to check", ("n", watch))}" : null);
            Add(Pane.Inbox, L("Inbox"), "\uE715", unread > 0 ? unread : null, P.Accent, unread > 0 ? Lf("Inbox, {n}", ("n", unread)) : null);
            Add(Pane.Sharing, L("Vaults and sharing"), "\uE716", null);
            Add(Pane.Agents, L("Agents"), "\uE99A", null);
            Add(new Filter.Archive(), L("Archive"), "\uE7B8", null);
            Add(new Filter.Trash(), L("Recently Deleted"), "\uE74D", null);
        }
        updatingList = false;
        SelectSidebar();
        if (update.Child == null && MainWindow.Instance.Updater?.Version != null) update.Child = NavButton("\uE777", Updater.Action, MainWindow.Instance.Updater.Act);
        if (sidebar.Child != null) return;
        var settingsRow = NavButton("\uE713", L("Settings"), () => ShowSettings());
        var lockRow = NavButton("\uE72E", Lf("Lock ({keys})", ("keys", "Ctrl+L")), model.Lock);
        var feedbackRow = NavButton("\uED15", L("Feedback"), () => Feedback.Send(model));
        // The main menu: what has no button of its own.
        var menu = Icon(Symbol.More, L("Main menu"), () => { });
        menu.Flyout = MainMenu();
        var g = new Grid();
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.Children.Add(Spread(Wordmark(22).Also(w => { w.Margin = new Thickness(12, 4, 0, 16); w.VerticalAlignment = VerticalAlignment.Top; }), menu.Also(m => m.VerticalAlignment = VerticalAlignment.Top)));
        Grid.SetRow(sideList, 1);
        g.Children.Add(sideList);
        var bottom = Col(2, update, settingsRow, feedbackRow, lockRow);
        Grid.SetRow(bottom, 2);
        g.Children.Add(bottom);
        sidebar.Child = g;
    }

    /// <summary>What the Categories and Tags rows carry where the others have their filter or page: what they fold.</summary>
    sealed record FoldRow(string Part);
    const string CategoriesFold = "categories", TagsFold = "tags";

    /// <summary>What folds a row away with it: Categories, Tags or its account (by id). An account's own row and a locked one's Unlock always show.</summary>
    static string? Under(object row) => row switch
    {
        Filter.Kind => CategoriesFold,
        Filter.Tag => TagsFold,
        Filter.Vault v => v.Account,
        AccountRow { Part: AccountPart.NewVault or AccountPart.People } r => r.Account,
        _ => null,
    };

    bool IsOpen(string part) => part == CategoriesFold ? model.Store.CategoriesOpen : !model.Store.Folded.Contains(part);

    /// <summary>Folds <paramref name="part"/> or opens it, kept on this PC. <paramref name="row"/>, drawn again, has the keyboard: itself, or its arrow.</summary>
    void Fold(string part, object row)
    {
        var open = !IsOpen(part);
        try { if (part == CategoriesFold) model.Store.CategoriesOpen = open; else model.Store.Fold(part, !open); } catch (Exception) { } // only a convenience
        Sidebar();
        BuildVaultMenu();
        sideList.UpdateLayout(); // the new row takes the keyboard only once it's laid out
        var item = sideList.Items.OfType<ListViewItem>().FirstOrDefault(i => Equals(i.Tag, row));
        ((item?.Content as Grid)?.Children.OfType<Button>().FirstOrDefault() ?? (Control?)item)?.Focus(FocusState.Programmatic);
    }

    /// <summary>The arrow of something that folds: down when it's open, to its rows' side when not.</summary>
    static FontIcon FoldArrow(bool open) => Glyph(open ? "\uE70D" : Chevron, 10, P.Muted);

    /// <summary>What an account's rows carry: which account, and what the row opens.</summary>
    public sealed record AccountRow(string Account, AccountPart Part);
    public enum AccountPart { Settings, Unlock, NewVault, People }

    /// <summary>An account's row, opened: its page in Settings (where a locked one unlocks), its People, or a new vault in it.</summary>
    void Go(AccountRow r)
    {
        if (r.Part == AccountPart.NewVault) Dialogs.Run(model, () => Dialogs.NewVault(model, view.XamlRoot, r.Account, GoTo));
        else ShowSettings(r);
    }

    /// <summary>
    /// An account over its vaults: its username and server, which open its page in Settings, after the arrow that folds
    /// what's under it (none on a locked one, whose Unlock always shows).
    /// </summary>
    void AccountHeading(AccountRow r, string spoken)
    {
        if (model.KnownAccount(r.Account) is not { } k) return;
        var locked = model.Account(k.Id) == null;
        var names = Col(0, T(k.Username, 14, semibold: true, wrap: false), T(k.Host + (locked ? " · " + L("Locked") : ""), 12, P.Muted, wrap: false));
        names.VerticalAlignment = VerticalAlignment.Center;
        var row = Spread(names, Glyph("\uE713", 14, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center));
        // Every account's name starts where its vaults' names do.
        if (locked) names.Margin = new Thickness(28, 0, 0, 0);
        else
        {
            var open = IsOpen(k.Id);
            var arrow = new Button
            {
                Content = FoldArrow(open),
                Width = 32,
                Height = 32,
                Padding = new Thickness(0),
                Margin = new Thickness(-8, 0, 0, 0),
                Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                BorderThickness = new Thickness(0),
            };
            AutomationProperties.SetName(arrow, $"{VaultsOf(k)}, {(open ? L("Expanded") : L("Collapsed"))}");
            ToolTipService.SetToolTip(arrow, L("Vaults"));
            arrow.Click += (_, _) => Fold(k.Id, r);
            foreach (var c in row.Children) Grid.SetColumn((FrameworkElement)c, Grid.GetColumn((FrameworkElement)c) + 1);
            row.ColumnDefinitions.Insert(0, new ColumnDefinition { Width = GridLength.Auto });
            row.Children.Insert(0, arrow);
        }
        var item = new ListViewItem
        {
            Content = row,
            Tag = r,
            MinHeight = 48,
            Margin = new Thickness(0, 8, 0, 0),
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
        };
        AutomationProperties.SetName(item, spoken);
        AutomationProperties.SetHelpText(item, L("Account settings"));
        ToolTipService.SetToolTip(item, L("Account settings"));
        OnPress(item, () => Go(r));
        sideList.Items.Add(item);
    }

    /// <summary>What an account's arrow folds, for a screen reader: several accounts each have one.</summary>
    static string VaultsOf(KnownAccount k) => $"{L("Vaults")}, {Lf("{name} on {host}", ("name", k.Username), ("host", k.Host))}";

    /// <summary>A row that does something when it's pressed (a click, Enter or Space), not when the arrows reach it, nor when a button in it is.</summary>
    static void OnPress(ListViewItem item, Action act)
    {
        item.Tapped += (_, e) => { if (OnButton(e.OriginalSource, item)) return; e.Handled = true; act(); };
        item.PreviewKeyDown += (_, e) =>
        {
            if (e.Key is not (VirtualKey.Enter or VirtualKey.Space) || OnButton(e.OriginalSource, item)) return;
            e.Handled = true;
            act();
        };
    }

    /// <summary>The sidebar row of the list or page shown (none for one that's folded away).</summary>
    public void SelectSidebar() => Quietly(() =>
    {
        object current = pane is Pane.Watchtower or Pane.Inbox or Pane.Sharing or Pane.Agents ? pane : pane == Pane.Settings ? settings?.At ?? (object)"none" : model.Filter;
        sideList.SelectedItem = sideList.Items.OfType<ListViewItem>().FirstOrDefault(i => Equals(i.Tag, current));
    });

    /// <summary>Categories or Tags: a click, Enter or Space shows or hides the kinds or tags under it.</summary>
    void FoldHeading(FoldRow r, string name, string glyph)
    {
        var open = IsOpen(r.Part);
        var row = Spread(Row(12, Glyph(glyph, 16, P.Accent), T(name, 14, wrap: false)), FoldArrow(open));
        var item = new ListViewItem { Content = row, Tag = r, MinHeight = 40, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        if (r.Part == TagsFold) item.Margin = new Thickness(0, 8, 0, 0); // apart from the accounts, as they are from each other
        AutomationProperties.SetName(item, $"{name}, {(open ? L("Expanded") : L("Collapsed"))}");
        OnPress(item, () => Fold(r.Part, r));
        sideList.Items.Add(item);
    }

    /// <summary>Sync now and Keyboard Shortcuts, which have keys but no buttons.</summary>
    MenuFlyout MainMenu()
    {
        var m = new MenuFlyout();
        foreach (var i in MainMenuItems()) m.Items.Add(i);
        return m;
    }

    IEnumerable<MenuFlyoutItem> MainMenuItems()
    {
        var sync = new MenuFlyoutItem { Text = L("Sync now"), Icon = new SymbolIcon(Symbol.Sync), KeyboardAcceleratorTextOverride = "F5" };
        sync.Click += (_, _) => model.SyncAll(asked: true);
        yield return sync;
        var keys = new MenuFlyoutItem { Text = L("Keyboard Shortcuts"), Icon = new FontIcon { Glyph = "\uE765" }, KeyboardAcceleratorTextOverride = "Ctrl+?" };
        keys.Click += (_, _) => _ = ShowShortcuts();
        yield return keys;
    }


    /// <summary>
    /// A sidebar vault takes the dragged items when you can write to it and they aren't all in it already; it lights up
    /// under the pointer.
    /// </summary>
    void DropTarget(ListViewItem item, VaultInfo v)
    {
        // The vault as it is now: the sidebar isn't drawn again when only a role changes.
        VaultInfo? Now() => model.Vault(v.AccountId, v.Id);
        bool Takes(DragEventArgs e) => e.DataView.Properties.ContainsKey(DragMark) && dragged is { } d && Now()?.Role is Role r && r != Role.Reader && !d.All(x => x.Vault == v.Id);
        void Light(bool on)
        {
            if (on) item.Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Windows.UI.Color.FromArgb(72, P.Accent.Color.R, P.Accent.Color.G, P.Accent.Color.B));
            else item.ClearValue(Control.BackgroundProperty);
        }
        item.AllowDrop = true;
        item.DragOver += (_, e) =>
        {
            var takes = Takes(e);
            e.AcceptedOperation = takes ? Windows.ApplicationModel.DataTransfer.DataPackageOperation.Move : Windows.ApplicationModel.DataTransfer.DataPackageOperation.None;
            if (takes) e.DragUIOverride.Caption = draggedCaption;
            Light(takes);
        };
        item.DragLeave += (_, _) => Light(false);
        item.Drop += (_, e) =>
        {
            Light(false);
            if (!Takes(e)) return;
            var d = dragged!;
            var to = Now()!;
            dragged = null;
            // One item as Move to vault… moves one; several go through the batched move with its progress.
            if (d.Count == 1)
            {
                var r = d[0];
                void Go() => model.Move(r, to, moved => Gone(r, moved));
                if (!AskFirst(r, Go)) Go();
            }
            else Dialogs.Run(model, () => Dialogs.MoveMany(model, view.XamlRoot, d, to));
        };
    }

    /// <summary>Marks the list's own drags, so nothing dragged in from elsewhere is taken for them.</summary>
    const string DragMark = "plaintext-items";

    static bool Down(VirtualKey k) => Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(k).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down);

    public static IEnumerable<DependencyObject> Descendants(DependencyObject e)
    {
        for (var i = 0; i < Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChildrenCount(e); i++)
        {
            var c = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChild(e, i);
            yield return c;
            foreach (var d in Descendants(c)) yield return d;
        }
    }

    static Button NavButton(string glyph, string name, Action onClick)
    {
        var b = new Button
        {
            Content = Row(12, Glyph(glyph, 16, P.Muted), T(name, 14)),
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
            BorderThickness = new Thickness(0),
            Padding = new Thickness(12, 10, 12, 10),
        };
        AutomationProperties.SetName(b, name);
        b.Click += (_, _) => onClick();
        return b;
    }

    /// <summary>A list from the sidebar or the vault menu: a page open in the item pane goes, and the list's item shows.</summary>
    void GoTo(Filter f)
    {
        if (pane is Pane.Settings or Pane.Watchtower or Pane.Inbox or Pane.Sharing or Pane.Agents)
        {
            pane = Pane.None;
            (inbox, sharing, agents) = (null, null, null);
            ShowPane();
        }
        wantPick = true;
        model.SetFilter(f);
    }

    void BuildVaultMenu()
    {
        var menu = new MenuFlyout();
        // The kinds and the tags are in menus of their own, and so is what's under an account folded in the sidebar.
        MenuFlyoutSubItem? sub = null;
        string? subOf = null;
        foreach (var (f, name, glyph, count) in Filters().Append((new Filter.Archive(), L("Archive"), "\uE7B8", null)).Append((new Filter.Trash(), L("Recently Deleted"), "\uE74D", null)))
        {
            if (f is Filter.Archive) menu.Items.Add(new MenuFlyoutSeparator());
            if (f is FoldRow fold)
            {
                if (fold.Part == TagsFold) menu.Items.Add(new MenuFlyoutSeparator());
                menu.Items.Add(sub = new MenuFlyoutSubItem { Text = name, Icon = new FontIcon { Glyph = glyph } });
                subOf = fold.Part;
                continue;
            }
            var i = new MenuFlyoutItem { Text = count == null ? name : $"{name} ({count})", Icon = new FontIcon { Glyph = glyph } };
            if (f is AccountRow r)
            {
                if (r.Part == AccountPart.Settings) menu.Items.Add(new MenuFlyoutSeparator());
                else if (model.KnownAccount(r.Account) is { } k) AutomationProperties.SetName(i, $"{name}, {Text.AccountLabel(k.Server, k.Username)}");
                i.Click += (_, _) => Go(r);
            }
            else if (f is Filter to) i.Click += (_, _) => GoTo(to);
            if (Under(f) is not { } part || (part != subOf && IsOpen(part))) { menu.Items.Add(i); continue; }
            if (part != subOf)
            {
                subOf = part;
                menu.Items.Add(sub = new MenuFlyoutSubItem { Text = L("Vaults"), Icon = new FontIcon { Glyph = "\uE72E" } });
                if (model.KnownAccount(part) is { } whose) AutomationProperties.SetName(sub, VaultsOf(whose));
            }
            sub!.Items.Add(i);
        }
        menu.Items.Add(new MenuFlyoutSeparator());
        var into = model.Filter is Filter.Vault iv && model.CanWrite(iv.Account, iv.Id) ? FilterName(iv) : null;
        var im = new MenuFlyoutItem { Text = into == null ? L("Import…") : Lf("Import into {name}…", ("name", into)), Icon = new FontIcon { Glyph = "\uE8B5" } };
        im.Click += (_, _) => Dialogs.Run(model, () => Dialogs.Import(model, view.XamlRoot));
        menu.Items.Add(im);
        var wt = new MenuFlyoutItem { Text = model.Watch.Length > 0 ? $"{L("Watchtower")} ({model.Watch.Length})" : L("Watchtower"), Icon = new FontIcon { Glyph = "\uEA18" } };
        wt.Click += (_, _) => ShowWatchtower();
        menu.Items.Add(wt);
        var unread = model.InboxCount;
        foreach (var (text, glyph, p) in new[] { (unread > 0 ? $"{L("Inbox")} ({unread})" : L("Inbox"), "\uE715", Pane.Inbox), (L("Vaults and sharing"), "\uE716", Pane.Sharing), (L("Agents"), "\uE99A", Pane.Agents) })
        {
            var i = new MenuFlyoutItem { Text = text, Icon = new FontIcon { Glyph = glyph } };
            i.Click += (_, _) => Show(p);
            menu.Items.Add(i);
        }
        var s = new MenuFlyoutItem { Text = L("Settings"), Icon = new FontIcon { Glyph = "\uE713" } };
        s.Click += (_, _) => ShowSettings();
        menu.Items.Add(s);
        menu.Items.Add(new MenuFlyoutSeparator());
        foreach (var i in MainMenuItems()) menu.Items.Add(i);
        var fb = new MenuFlyoutItem { Text = L("Send feedback…"), Icon = new FontIcon { Glyph = "\uED15" } };
        fb.Click += (_, _) => Feedback.Send(model);
        menu.Items.Add(fb);
        var l = new MenuFlyoutItem { Text = L("Lock"), Icon = new FontIcon { Glyph = "\uE72E" } };
        l.Click += (_, _) => model.Lock();
        menu.Items.Add(l);
        vaultMenu.Content = T(FilterName(model.Filter), 18, semibold: true, wrap: false);
        vaultMenu.Flyout = menu;
        AutomationProperties.SetName(vaultMenu, L("Choose vault"));
    }

    void Import() => Dialogs.Run(model, () => Dialogs.Import(model, view.XamlRoot));

    /// <summary>The search, typed or cleared from outside the box (typing in the list, Escape): its top match is selected.</summary>
    void SetSearch(string text)
    {
        search.Text = text;
        wantTop = true;
        model.SetQuery(text);
        search.Focus(FocusState.Keyboard);
        // The caret after what's typed, so the next letters follow it.
        if (FindChild<TextBox>(search) is { } box) box.SelectionStart = box.Text.Length;
    }

    static T? FindChild<T>(DependencyObject d) where T : DependencyObject
    {
        for (var i = 0; i < Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChildrenCount(d); i++)
        {
            var c = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetChild(d, i);
            if (c is T t) return t;
            if (FindChild<T>(c) is { } x) return x;
        }
        return null;
    }

    /// <summary>Where a new item shows up once saved: every item, or a vault you can add to.</summary>
    bool OffersNew => model.Filter switch
    {
        Filter.All => true,
        Filter.Vault v => model.CanWrite(v.Account, v.Id),
        _ => false,
    };

    void BuildList()
    {
        updatingList = true;
        list.Items.Clear();
        // Recently Deleted's list selects one item at a time, and its items don't drag.
        list.SelectionMode = model.Filter is Filter.Trash ? ListViewSelectionMode.Single : ListViewSelectionMode.Extended;
        list.CanDragItems = model.Filter is not Filter.Trash;
        var items = model.Items;
        BuildSetup();
        // Several selected: the ones still in the list stay (a search or a vault keeps its matches; moved or deleted ones go).
        if (picked.Count > 0)
        {
            var shown = items.Select(Ref).ToHashSet();
            var still = picked.Where(shown.Contains).ToList();
            if (still.Count != picked.Count)
            {
                picked = still.Count > 1 ? still : [];
                if (pane == Pane.Many)
                {
                    // One left opens beside the list; one page at a time, the list stays.
                    // A person's pick, not the list's; a search that left it doesn't put its top match in its place.
                    if (picked.Count == 0) (selected, pane, auto, wantTop) = still.Count == 1 ? (still[0], narrow ? Pane.None : Pane.Item, false, false) : (null, Pane.None, false, wantTop);
                    ShowPane();
                    Layout(view.ActualWidth);
                }
            }
        }
        if (items.Length == 0)
        {
            // The list's own pick goes with it (beside the list, or under an empty list's place that takes the window), so
            // nothing hidden stays selected; an item a person opened from elsewhere stays, beside the empty list.
            if (pane == Pane.Item && (auto || wantTop || wantPick) && (!narrow || model.Query.Length == 0)) { selected = null; pane = Pane.None; auto = false; }
            wantTop = wantPick = false;
            // The item pane says a search found nothing when it's free; otherwise (one page at a time, or an item kept
            // open beside it) the list does.
            listHost.Child = model.Query.Length == 0 ? EmptyList() : narrow || pane != Pane.None ? NoMatch() : null;
            updatingList = false;
            Reselect();
            return;
        }
        listHost.Child = list;
        var favorites = model.Filter is Filter.Favorites or Filter.Nearby or Filter.Trash || model.Store.SortRecent ? [] : items.Where(i => i.Favorite).ToArray();
        var rows = new List<ItemRef?>();
        // A few screens of rows (MoreRows): the same list drawn again (a sync, a save) keeps as many as it had.
        if ((model.Filter, model.Query) != drawnFor) (drawnFor, drawnRows) = ((model.Filter, model.Query), ListPage);
        undrawn.Clear();
        void Put(Func<ListViewItem> row) { if (list.Items.Count < drawnRows && undrawn.Count == 0) list.Items.Add(row()); else undrawn.Enqueue(row); }
        void Section(string name) { Put(() => new ListViewItem { Content = Label(name), IsEnabled = false, MinHeight = 28, Padding = new Thickness(16, 12, 16, 4) }); rows.Add(null); }
        void Add(ItemSummary s) { Put(() => ItemRow(s)); rows.Add(new ItemRef(s.AccountId, s.VaultId, s.Id)); }
        if (favorites.Length > 0) Section(L("Favorites"));
        foreach (var s in favorites) Add(s);
        if (favorites.Length > 0) Section(L("All items"));
        foreach (var s in items.Where(i => !favorites.Contains(i))) Add(s);
        if (model.Filter is Filter.Trash) Put(() => new ListViewItem { Content = Muted(TrashNote, 12), IsEnabled = false, Padding = new Thickness(16) });
        // Several picked: all their rows, so a Ctrl+ or Shift+click (which reads the picks off the rows) keeps every one.
        if (picked.Count > 1) { while (undrawn.Count > 0) list.Items.Add(undrawn.Dequeue()()); drawnRows = list.Items.Count; }
        // UI.md "Desktop selection": while the item shows beside the list, one is always selected.
        var top = wantTop;
        var newList = wantPick;
        wantTop = wantPick = false;
        var current = pane is Pane.Item or Pane.Edit ? selected : null;
        int? Row(ItemRef? r) => r == null ? null : rows.IndexOf(r) is var i and >= 0 ? i : null;
        // An item a person opened stays open even when it isn't in this list (Quick Access's Open, a move to another
        // vault): only the list's own pick, a changed search or nothing open picks again.
        var repick = pane == Pane.None || (pane == Pane.Item && (auto || top || newList || selected == null));
        int? at = repick ? Model.Pick(rows, current, model.Store.LastItem, top, beside: !narrow) : Row(current);
        updatingList = false;
        if (at is int n && rows[n] is { } pick && (pick != selected || pane != Pane.Item) && pane is Pane.None or Pane.Item)
        {
            auto = true;
            selected = pick;
            pane = Pane.Item;
            detail = null;
            Remember();
            ShowPane();
            // Drawn now for this version: Refresh needn't draw it a second time.
            shownVersion = model.Version;
        }
        // The list selects what's open, or the several picked (or, one page at a time, the one Ctrl+clicked).
        Reselect();
    }

    const int ListPage = 60;
    /// <summary>
    /// The list's rows not made yet, in order: it draws <see cref="ListPage"/> at a time, more as it scrolls near its end
    /// and all of them before Ctrl+A. Making ~1,400 rows on each search key held the window up (#1804). An item open
    /// further down still shows beside the list; its row is selected once drawn.
    /// </summary>
    readonly Queue<Func<ListViewItem>> undrawn = new();
    /// <summary>Which list is drawn (its filter and search), and how many of its rows.</summary>
    (Filter?, string) drawnFor;
    int drawnRows = ListPage;

    void MoreRows(int count = ListPage)
    {
        if (undrawn.Count == 0) return;
        count = Math.Min(count, undrawn.Count);
        Quietly(() => { for (var i = 0; i < count; i++) list.Items.Add(undrawn.Dequeue()()); });
        drawnRows = list.Items.Count;
        Reselect();
    }

    /// <summary>The row of <paramref name="r"/> selected without opening anything (null: none).</summary>
    void SelectRow(ItemRef? r)
    {
        updatingList = true;
        // Several selected before: setting one that's among them leaves the others selected.
        if (list.SelectedItems.Count > 1) list.SelectedItems.Clear();
        list.SelectedItem = r == null ? null : list.Items.OfType<ListViewItem>().FirstOrDefault(i => i.Tag is ItemSummary s && Is(s, r));
        updatingList = false;
    }

    /// <summary>The item selected is the one selected at the next launch, once the selection settles (not on each arrow key).</summary>
    void Remember()
    {
        saveLast.Stop();
        saveLast.Start();
    }

    public static ItemRef Ref(ItemSummary s) => new(s.AccountId, s.VaultId, s.Id);

    /// <summary>Changes the list's selection without it opening anything.</summary>
    void Quietly(Action a)
    {
        var was = updatingList;
        updatingList = true;
        try { a(); }
        finally { updatingList = was; }
    }

    /// <summary>Selects in the list what's picked: the several items, or the one open.</summary>
    void Reselect() => Quietly(() =>
    {
        var rows = list.Items.OfType<ListViewItem>().Where(i => i.Tag is ItemSummary);
        if (picked.Count < 2)
        {
            if (list.SelectedItems.Count > 1) list.SelectedItems.Clear();
            list.SelectedItem = selected == null ? null : rows.FirstOrDefault(i => Is((ItemSummary)i.Tag, selected));
            // Picked but not opened (one page at a time), and gone from the list: nothing stays picked unseen.
            if (list.SelectedItem == null && narrow && pane == Pane.None) selected = null;
            return;
        }
        // Through the list's own selection: IsSelected on rows just added doesn't show.
        var set = picked.ToHashSet();
        list.SelectedItems.Clear();
        foreach (var i in rows) if (set.Contains(Ref((ItemSummary)i.Tag))) list.SelectedItems.Add(i);
    });

    /// <summary>Several items selected: the item pane (or, one page at a time, the bar under the list) says how many, with what to do.</summary>
    void PickMany(List<ItemRef> refs)
    {
        // The editor's changes are asked about first; meanwhile the list shows its item alone again.
        if (AskFirst(() => { PickMany(refs); Reselect(); })) { Reselect(); return; }
        picked = refs;
        selected = null;
        auto = false;
        editor = null;
        pane = Pane.Many;
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>Escape: back to one item, the focused one if it's picked (or, one page at a time, to none).</summary>
    void ToOne()
    {
        var keep = FocusManager.GetFocusedElement(view.XamlRoot) is ListViewItem { Tag: ItemSummary s } && picked.Contains(Ref(s)) ? Ref(s) : picked[0];
        picked = [];
        if (narrow) { pane = Pane.None; ShowPane(); Layout(view.ActualWidth); }
        else Open(keep);
        Reselect();
    }

    /// <summary>The merged item is the one left selected, with one of the others still in the list too, unless something else was picked meanwhile.</summary>
    void Merged(ItemRef keep)
    {
        if (pane != Pane.Many || !picked.Contains(keep)) return;
        picked = [keep];
        selected = keep;
        ToOne();
    }

    /// <summary>What can be done to the several items selected: Move to vault…, Merge…, Delete, with why Merge… is off under them. Read-only vaults' items can be none of them.</summary>
    StackPanel ManyActions(HorizontalAlignment align)
    {
        var refs = picked.ToList();
        var any = refs.Any(r => model.CanWrite(r.Account, r.Vault));
        var move = Primary(L("Move to vault…"), () => Dialogs.Run(model, async () =>
        {
            if (await Dialogs.Move(model, view.XamlRoot, refs) is { } to) await Dialogs.MoveMany(model, view.XamlRoot, refs, to);
        }), any);
        var off = model.MergeOff(refs);
        var merge = Secondary(L("Merge…"), () => Dialogs.Run(model, () => Dialogs.Merge(model, view.XamlRoot, refs, Merged)), off == null && refs.DistinctBy(r => r.Item).Count() > 1 && !model.Running.Contains(Model.Merging));
        var delete = Secondary(L("Delete"), () => model.DeleteMany(refs), any);
        delete.Foreground = P.Danger;
        return Col(8, Wrap(8, move, merge, delete).Also(w => w.HorizontalAlignment = align),
            off == null ? null : Muted(off).Also(t => t.TextAlignment = align == HorizontalAlignment.Center ? TextAlignment.Center : TextAlignment.Start));
    }

    UIElement ManyView()
    {
        var col = Col(16, Glyph("\uE8B3", 48, P.Line).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
            T(Lf("{n} items selected", ("n", picked.Count)), 20, semibold: true).Also(t => t.TextAlignment = TextAlignment.Center),
            Muted(L("Ctrl+click adds or removes an item, and Shift+click selects a range. Escape goes back to one.")).Also(t => t.TextAlignment = TextAlignment.Center),
            ManyActions(HorizontalAlignment.Center));
        col.VerticalAlignment = VerticalAlignment.Center;
        col.MaxWidth = 420;
        col.Margin = new Thickness(24);
        return new Grid { Children = { col } };
    }

    static string TrashNote => L("Deleted items stay here for 30 days, then they're deleted for good.");

    static bool Is(ItemSummary s, ItemRef r) => s.AccountId == r.Account && s.VaultId == r.Vault && s.Id == r.Item;

    /// <summary>An empty list's place, taking the item's too: what it's for, and for every item (or a vault) what to do first.</summary>
    UIElement EmptyList()
    {
        string glyph, title, text;
        UIElement? actions = null;
        switch (model.Filter)
        {
            case Filter.Favorites: (glyph, title, text) = ("\uE734", L("No favorites yet"), L("Star an item to keep it here.")); break;
            case Filter.Nearby:
                (title, text) = model.Fix switch
                {
                    Fix.Looking => (L("Finding where you are…"), ""),
                    Fix.Denied => (L("Plaintext can’t see where you are"), L("Allow location for Plaintext in this device’s settings, then try again. Nearby uses it only while it’s open, and Plaintext sends it nowhere.")),
                    Fix.Failed => (L("Couldn’t find where you are"), L("Check that location is turned on for this device, then try again.")),
                    _ => (L("Nothing nearby"), L("Items with a location within a kilometer of you show here.")),
                };
                glyph = "\uE81D";
                if (model.Fix != Fix.Looking)
                    actions = Row(10, model.Fix == Fix.Denied ? Primary(L("Open Settings"), Location.OpenSettings) : null, Secondary(L("Look again"), model.LookNearby)).Also(r => r.HorizontalAlignment = HorizontalAlignment.Center);
                break;
            case Filter.Archive: (glyph, title, text) = ("\uE7B8", L("Nothing archived"), L("Archived items stay out of the way, but they're still here and in search.")); break;
            case Filter.Trash: (glyph, title, text) = ("\uE74D", L("Nothing deleted"), TrashNote); break;
            default:
                (glyph, title, text) = ("\uE8D7", L("No items yet"), L("Add your first login, or import from 1Password or Bitwarden."));
                if (OffersNew)
                    actions = Row(10, Primary(L("New item"), () => PickKind(at: listHost)).Also(b => b.MinWidth = 120), Secondary(L("Import…"), Import).Also(b => b.MinWidth = 120)).Also(r => r.HorizontalAlignment = HorizontalAlignment.Center);
                break;
        }
        return Status(glyph, title, text, actions);
    }

    static StackPanel Status(string glyph, string title, string text, UIElement? actions)
    {
        var col = Col(12, Glyph(glyph, 40, P.Muted).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
            T(title, 18, semibold: true).Also(t => { t.TextAlignment = TextAlignment.Center; t.HorizontalAlignment = HorizontalAlignment.Center; }),
            T(text, 14, P.Muted).Also(t => { t.TextAlignment = TextAlignment.Center; t.HorizontalAlignment = HorizontalAlignment.Center; }), actions);
        col.VerticalAlignment = VerticalAlignment.Center;
        col.Margin = new Thickness(24);
        col.MaxWidth = 420;
        return col;
    }

    /// <summary>A search that found nothing: says so, and (in every item, or a vault you can add to) offers a new item with the search as its title.</summary>
    UIElement NoMatch()
    {
        var q = model.Query.Trim();
        var offer = OffersNew;
        Button? add = null;
        if (offer)
        {
            add = Primary(L("New item"), () => { }).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Center; b.MinWidth = 120; });
            add.Click += (_, _) => PickKind(q, add);
        }
        return Status("\uE721", L("No matches"), offer ? Lf("Nothing in this list matches “{query}”. New item starts one with that title.", ("query", q)) : Lf("Nothing in this list matches “{query}”.", ("query", q)), add);
    }

    /// <summary>What the item pane shows with nothing open: that the search found nothing, else nothing.</summary>
    string EmptyKey() => model.Items.Length == 0 && model.Query.Length > 0 ? $"{model.Query}|{OffersNew}" : "";

    /// <summary>
    /// Getting started (UI.md "Home"): one step at a time in a card over the list, drawn like an item, until each is done
    /// or dismissed on this PC. Not during a search, nor over Favorites, Archive or Recently Deleted.
    /// </summary>
    void BuildSetup()
    {
        var shown = model.Query.Length == 0 && model.Filter is Filter.All or Filter.Vault or Filter.Kind or Filter.Tag;
        // The Store build can't connect a browser, so its card has no such step.
        var paired = Native.StoreBuild || (MainWindow.Instance.Pipe?.Clients.Paired.Any(p => !p.Cli) ?? false);
        var (import, browser) = shown ? Model.SetupSteps(model.Store, model.Total, paired, offerImport: model.Items.Length > 0) : (false, false);
        // Over Nearby's items: how rough the position is, when that's why something farther away is listed, and another look.
        if (model.Filter is Filter.Nearby && model.Items.Length > 0)
        {
            setupHost.Tag = "nearby";
            var rough = model.Here?.Accuracy > 1000 ? Muted(Lf("This device knows where you are only to within {distance}, so some of these may be farther away.", ("distance", Text.Distance(model.Here.Accuracy))), 12) : null;
            setupHost.Child = Col(6, rough, Secondary(L("Look again"), model.LookNearby, enabled: model.Fix != Fix.Looking).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left)).Also(c => c.Margin = new Thickness(16, 0, 16, 8));
            return;
        }
        var key = import ? "import" : browser ? "browser" : null;
        if ((setupHost.Tag as string) == key) return;
        setupHost.Tag = key;
        setupHost.Child = key == null ? null
            : import ? SetupCard("\uE8B5", L("Import your passwords"), L("From 1Password, Bitwarden or CSV."), L("Import…"), Import, () => model.Store.Imported = true)
            : SetupCard("\uE774", L("Connect your browser"), L("Fills in logins and passkeys."), L("Get the extension"), () => _ = Launcher.LaunchUriAsync(new Uri("https://getplaintext.org/#get-extension")), () => model.Store.BrowserDismissed = true);
    }

    UIElement SetupCard(string glyph, string title, string sub, string button, Action act, Action dismiss)
    {
        var tile = new Border { Width = 40, Height = 40, CornerRadius = new CornerRadius(10), Background = P.Code, VerticalAlignment = VerticalAlignment.Top, Child = Glyph(glyph, 18, P.Accent).Also(g => { g.HorizontalAlignment = HorizontalAlignment.Center; g.VerticalAlignment = VerticalAlignment.Center; }) };
        var go = new Button { Content = button, CornerRadius = new CornerRadius(8), Margin = new Thickness(0, 8, 0, 0) };
        go.Click += (_, _) => act();
        // Clear of the ✕, and nothing wraps at the smallest window.
        var text = Col(2, T(title, 14, semibold: true, wrap: false).Also(t => t.Margin = new Thickness(0, 0, 32, 0)), T(sub, 12, P.Muted, wrap: false), go);
        var row = new Grid { ColumnSpacing = 12 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.Children.Add(tile);
        Grid.SetColumn(text, 1);
        row.Children.Add(text);
        var close = Icon(Symbol.Cancel, Lf("Dismiss {title}", ("title", title)), () =>
        {
            try { dismiss(); } catch (Exception e) { model.Show(e); return; }
            BuildSetup();
        });
        close.HorizontalAlignment = HorizontalAlignment.Right;
        close.VerticalAlignment = VerticalAlignment.Top;
        close.Margin = new Thickness(0, -6, -6, 0);
        var card = new Grid { Children = { row, close } };
        Grid.SetColumnSpan(close, 1);
        return new Border
        {
            Child = card,
            Background = P.Surface,
            BorderBrush = P.Line,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(12),
            Padding = new Thickness(12),
            Margin = new Thickness(12, 0, 12, 8),
            MaxWidth = 640,
        }.Also(b => AutomationProperties.SetName(b, title));
    }

    /// <summary>A row's secondary line, naming the vault where there's more than one.</summary>
    public string WithVault(ItemSummary s) => model.Accounts.Length > 1 || model.Vaults.Length > 1
        ? string.Join(" · ", new[] { s.Subtitle, s.VaultName.Length > 0 ? Text.VaultName(s.VaultName) : "" }.Where(x => x.Length > 0)) : s.Subtitle;

    /// <summary>A row: its tile, title (in full in a tooltip when cut short), secondary line; right-click for the quick actions, a copy button on hover.</summary>
    ListViewItem ItemRow(ItemSummary s)
    {
        var r = new ItemRef(s.AccountId, s.VaultId, s.Id);
        var secondary = model.Filter is Filter.Vault ? s.Subtitle : WithVault(s);
        if (model.Meters.TryGetValue(r.Key, out var meters)) secondary = string.Join(" · ", new[] { Text.Distance(meters), secondary }.Where(x => x.Length > 0));
        var titleText = T(Text.Untitled(s.Title), 14, semibold: true, wrap: false);
        titleText.IsTextTrimmedChanged += (t, _) => ToolTipService.SetToolTip(t, t.IsTextTrimmed ? t.Text : null);
        var title = Row(4, titleText,
            s.Favorite ? Glyph("\uE735", 12, new Microsoft.UI.Xaml.Media.SolidColorBrush(Windows.UI.Color.FromArgb(255, 0xE0, 0xA8, 0))).Also(g => AutomationProperties.SetName(g, L("Favorite"))) : null);
        var text = Col(2, title, secondary.Length > 0 ? T(secondary, 13, P.Muted, wrap: false) : null);
        text.VerticalAlignment = VerticalAlignment.Center;
        // Shown on hover only, so titles get the row's width otherwise (the copy shortcuts reach the selected item).
        var copy = s.HasPassword ? Icon(Symbol.Copy, L("Copy password"), () => model.CopyField(r, "password"), P.Accent) : null;
        if (copy != null) copy.Visibility = Visibility.Collapsed;
        var row = Spread(Row(12, Icons.Tile(model, s), text), copy);
        row.Margin = new Thickness(16, 6, 8, 6);
        var item = new ListViewItem { Content = Swipes(s, r, row), Tag = s, MinHeight = 60, HorizontalContentAlignment = HorizontalAlignment.Stretch, Padding = new Thickness(0) };
        AutomationProperties.SetName(item, Text.Untitled(s.Title) + (secondary.Length > 0 ? ", " + secondary : ""));
        if (copy != null)
        {
            item.PointerEntered += (_, _) => copy.Visibility = Visibility.Visible;
            item.PointerExited += (_, _) => copy.Visibility = Visibility.Collapsed;
        }
        item.ContextFlyout = Actions(s, r);
        // One page at a time, a row picked with Ctrl (so not opened) opens with a plain click, which doesn't change the selection.
        // Not a tap on its copy button.
        item.AddHandler(UIElement.TappedEvent, new TappedEventHandler((_, e) =>
        {
            if (OnButton(e.OriginalSource, item)) return;
            if (narrow && pane == Pane.None && item.IsSelected && !Down(VirtualKey.Control) && !Down(VirtualKey.Shift)) Open(r);
        }), true);
        return item;
    }

    /// <summary>
    /// A row's swipes on a touch screen: copy password (leading); Favorite, Archive, Delete (trailing), or Restore in
    /// Recently Deleted.
    /// </summary>
    SwipeControl Swipes(ItemSummary s, ItemRef r, UIElement row)
    {
        static SwipeItem Swipe(string text, string glyph, Microsoft.UI.Xaml.Media.Brush color, Action a)
        {
            var i = new SwipeItem { Text = text, IconSource = new FontIconSource { Glyph = glyph }, Background = color, Foreground = P.AccentFg, BehaviorOnInvoked = SwipeBehaviorOnInvoked.Close };
            i.Invoked += (_, _) => a();
            return i;
        }
        var swipe = new SwipeControl { Content = row, Tag = s };
        if (s.HasPassword && s.Trashed == 0)
            swipe.LeftItems = new SwipeItems { Mode = SwipeMode.Execute }.Also(i => i.Add(Swipe(L("Copy password"), "\uE8C8", P.Accent, () => model.CopyField(r, "password"))));
        var writable = model.CanWrite(r.Account, r.Vault);
        var trailing = new SwipeItems { Mode = SwipeMode.Reveal };
        if (s.Trashed > 0)
        {
            if (writable) trailing.Add(Swipe(L("Restore"), "\uE777", P.Accent, () => model.Restore(r)));
        }
        else
        {
            var flagging = model.Running.Contains("flags/" + r.Key);
            if (!flagging) trailing.Add(Swipe(s.Favorite ? L("Remove from Favorites") : L("Add to Favorites"), s.Favorite ? "\uE8D9" : "\uE734", P.Warn, () => model.SetFlags(r, !s.Favorite, s.Archived)));
            if (writable)
            {
                if (!flagging) trailing.Add(Swipe(s.Archived ? L("Unarchive") : L("Archive"), "\uE7B8", P.Muted, () => model.SetFlags(r, s.Favorite, !s.Archived)));
                void Delete() => model.Delete(r, s.Title, () => Gone(r, null));
                trailing.Add(Swipe(L("Delete"), "\uE74D", P.Danger, () => { if (!AskFirst(r, Delete)) Delete(); }));
            }
        }
        if (trailing.Count > 0) swipe.RightItems = trailing;
        return swipe;
    }

    MenuFlyout Actions(ItemSummary s, ItemRef r)
    {
        var m = new MenuFlyout();
        void Add(string text, Action a, string? key = null, bool danger = false, bool enabled = true)
        {
            var i = new MenuFlyoutItem { Text = text, IsEnabled = enabled };
            if (key != null) i.KeyboardAcceleratorTextOverride = key;
            if (danger) i.Foreground = P.Danger;
            i.Click += (_, _) => a();
            m.Items.Add(i);
        }
        if (s.HasUsername) Add(L("Copy username"), () => model.CopyField(r, "username"), "Ctrl+Shift+C");
        if (s.HasPassword) Add(L("Copy password"), () => model.CopyField(r, "password"), "Ctrl+C");
        if (s.HasTotp) Add(L("Copy one-time code"), () => model.CopyField(r, "totp"), "Ctrl+Alt+C");
        if (m.Items.Count > 0) m.Items.Add(new MenuFlyoutSeparator());
        var flagging = model.Running.Contains("flags/" + r.Key);
        if (s.Trashed > 0)
        {
            if (model.CanWrite(r.Account, r.Vault))
            {
                Add(L("Restore"), () => model.Restore(r));
                Add(L("Delete for good"), () => _ = DeleteForGood(s, r), danger: true);
            }
        }
        else
        {
            Add(s.Favorite ? L("Remove from Favorites") : L("Add to Favorites"), () => model.SetFlags(r, !s.Favorite, s.Archived), enabled: !flagging);
            if (model.CanWrite(r.Account, r.Vault))
            {
                Add(s.Archived ? L("Unarchive") : L("Archive"), () => model.SetFlags(r, s.Favorite, !s.Archived), enabled: !flagging);
                Add(L("Edit"), () => Edit(r), "Ctrl+E");
                Add(L("Move to vault…"), () => Dialogs.Run(model, () => Move(r)));
                void Delete() => model.Delete(r, s.Title, () => Gone(r, null));
                Add(L("Delete"), () => { if (!AskFirst(r, Delete)) Delete(); }, danger: true);
            }
        }
        return m;
    }

    public async Task DeleteForGood(ItemSummary s, ItemRef r)
    {
        if (await Confirm(view.XamlRoot, Lf("Delete {title} for good?", ("title", Text.Untitled(s.Title))), L("It's gone from every device, with its attachments and history. This can't be undone."), L("Delete for good")))
        {
            Gone(r, null);
            model.DeleteForGood(r);
        }
    }

    // ----- The detail pane -----

    /// <summary>Leaving the editor with changes asks first; on Discard, <paramref name="then"/> runs again.</summary>
    public bool AskFirst(Action then)
    {
        if (pane != Pane.Edit || editor is not { Dirty: true } e) return false;
        _ = e.AskDiscard(() => { editor = null; then(); });
        return true;
    }

    /// <summary>
    /// Moving or deleting the item being edited asks first too; on Discard the item shows, and <paramref name="then"/> runs.
    /// An unchanged editor just closes, so nothing typed while the call runs is dropped unasked.
    /// </summary>
    bool AskFirst(ItemRef r, Action then)
    {
        if (pane != Pane.Edit || editor?.Ref != r) return false;
        if (AskFirst(() => { EditorClosed(null); then(); })) return true;
        EditorClosed(null);
        return false;
    }

    public void Open(ItemRef r)
    {
        if (AskFirst(() => Open(r))) return;
        auto = false;
        Remember();
        // Already shown: drawn again it would hide a revealed password.
        if (selected == r && pane == Pane.Item && detailPane.Child != null && openVersion == null) { SelectRow(r); Layout(view.ActualWidth); return; }
        selected = r;
        pane = Pane.Item;
        detail = null;
        (openVersion, closedVersion) = (null, null);
        SelectRow(r);
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>An item wherever it is (an item link's), in the list that has it.</summary>
    public void Show(ItemSummary s)
    {
        if (AskFirst(() => Show(s))) return;
        if (!model.Items.Any(i => Ref(i) == Ref(s)))
        {
            model.SetQuery("");
            model.SetFilter(s.Trashed > 0 ? new Filter.Trash() : s.Archived ? new Filter.Archive() : new Filter.All());
        }
        Open(Ref(s));
        Sidebar();
    }

    /// <summary>An earlier version of the open item, read-only in its place.</summary>
    public void OpenVersion(ItemRef r, ulong at)
    {
        if (pane != Pane.Item || selected != r) return;
        (openVersion, closedVersion, versionOpened) = ((r, at), null, true);
        ShowPane();
    }

    /// <summary>Back from an earlier version to the item, where its row has the keyboard.</summary>
    public void CloseVersion()
    {
        if (openVersion == null) return;
        (closedVersion, openVersion) = (openVersion, null);
        ShowPane();
    }

    /// <summary>The version is gone (restored, or dropped by a sync): the item shows as it is.</summary>
    public void VersionGone() => (openVersion, closedVersion) = (null, null);

    public bool TakeVersionOpened() { var o = versionOpened; versionOpened = false; return o; }

    public bool TakeClosedVersion(ItemRef r, ulong at)
    {
        if (closedVersion is not { } c || c.Item != r || c.At != at) return false;
        closedVersion = null;
        return true;
    }

    public void Close()
    {
        if (AskFirst(Close)) return;
        selected = null;
        pane = Pane.None;
        editor = null;
        auto = false;
        SelectRow(null);
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>Edit an item; <paramref name="changed"/> opens it with that already changed (Watchtower's new password).</summary>
    public void Edit(ItemRef r, ItemData? changed = null)
    {
        if (!model.CanWrite(r.Account, r.Vault) || model.Item(r) is not { } data || data.Trashed > 0 || Leaving(r)) return;
        if (AskFirst(() => Edit(r, changed))) return;
        selected = r;
        editor = new Editor(model, this, r.Account, r.Vault, r.Item, changed ?? data, data);
        pane = Pane.Edit;
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>A new item of <paramref name="kind"/>; <paramref name="title"/>, a search that found nothing, is its title.</summary>
    public void NewItem(string kind, string? title = null) => NewItem(Ffi.ItemTemplate(kind), title);

    /// <summary><paramref name="data"/>, from a kind's template or someone's own, as a new item. With <paramref name="original"/>, it's an unsaved change of that already, and gets no password.</summary>
    void NewItem(ItemData data, string? title, ItemData? original = null)
    {
        if (model.NewItemTarget() is not var (a, v)) { model.Say(L("There's no vault you can add items to yet.")); return; }
        if (AskFirst(() => NewItem(data, title, original))) return;
        if (original == null && data.Kind is "login" or "password") data = data with { Password = GenOptions.For(model.Store, GenScope.Item, prefill: true) };
        if (!string.IsNullOrWhiteSpace(title)) data = data with { Title = title.Trim() };
        editor = new Editor(model, this, a, v, null, data, original);
        pane = Pane.Edit;
        auto = false;
        SelectRow(null);
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>
    /// A site's *Open in authenticator app* (DESIGN "One-time code links"): asks for the login <paramref name="link"/>'s code
    /// goes in, the likeliest first, then opens the editor with it. Any page can open one, so nothing is saved until Save.
    /// </summary>
    public void AddCode(string link)
    {
        if (AskFirst(() => { EditorClosed(null); AddCode(link); })) return;
        Dialogs.Run(model, async () =>
        {
            var setup = Ffi.CodeSetup(link)!;
            var fresh = false;
            var add = Secondary(L("New login"), () => { fresh = true; MainWindow.Instance.ClosePopups(); }, icon: Symbol.Add);
            var who = string.Join(" · ", new[] { setup.Issuer, setup.Account }.Where(x => x.Length > 0));
            var chosen = await ItemDetail.PickItem(model, view.XamlRoot, L("Add a one-time code"),
                [Col(4, who.Length > 0 ? T(who, semibold: true) : null, Muted(L("Choose a login to add it to, then save."))), add], L("Search logins"), "", s => WithVault(s) is { Length: > 0 } x ? x : Text.KindName(s.Kind), query => model.Core.CodeLogins(link, query));
            if (model.Locked) return;
            if (fresh)
            {
                var blank = Ffi.ItemTemplate("login");
                NewItem(blank with { Title = setup.Issuer, Username = setup.Account, Totp = link }, null, blank);
            }
            else if (chosen != null && model.Item(Ref(chosen)) is { } data)
            {
                Show(chosen); // what the save goes back to, with the code to type into the site
                if (data.Totp == link) { model.Flash(L("Already saved in Plaintext")); return; }
                Edit(Ref(chosen), data with { Totp = link });
                if (data.Totp.Trim().Length > 0) editor?.Refused(L("This login already has a one-time code. Saving replaces it."));
            }
        });
    }

    /// <summary>Being deleted or moved: Edit doesn't open it meanwhile, or Gone would drop the changes without asking.</summary>
    public bool Leaving(ItemRef r) => model.Running.Contains("delete/" + r.Key) || model.Running.Contains("move/" + r.Key) || model.InBatch.Contains(r.Key);

    /// <summary>Move to vault; the item stays open where it went. Its editor's changes are asked about once a vault is chosen.</summary>
    public async Task Move(ItemRef r)
    {
        if (await Dialogs.Move(model, view.XamlRoot, r) is not { } to) return;
        void Go() => model.Move(r, to, moved => Gone(r, moved));
        if (!AskFirst(r, Go)) Go();
    }

    /// <summary>
    /// <paramref name="r"/> was deleted, or moved to <paramref name="moved"/>: what was open of it follows (or closes).
    /// A new item being written meanwhile stays, and so does its draft.
    /// </summary>
    public void Gone(ItemRef r, ItemRef? moved)
    {
        // Another page opened meanwhile (Settings, Watchtower, Inbox, Vaults and sharing, Agents): it stays.
        if (selected != r || pane is not (Pane.Item or Pane.Edit)) return;
        if (pane == Pane.Edit && editor?.Ref != r) { selected = moved; return; }
        editor = null;
        if (moved == null) { Close(); return; }
        pane = Pane.Item;
        selected = moved;
        auto = false;
        ShowPane();
        BuildList();
        Layout(view.ActualWidth);
    }

    /// <summary>The editor saved or was closed: back to the item (or nothing, for a new one that wasn't saved).</summary>
    public void EditorClosed(ItemRef? saved)
    {
        editor = null;
        if (saved != null) { selected = saved; pane = Pane.Item; auto = false; BuildList(); }
        else pane = selected != null ? Pane.Item : Pane.None;
        ShowPane();
        // A new item not saved: beside the list, one is selected again.
        if (pane == Pane.None) BuildList();
        Layout(view.ActualWidth);
    }

    /// <summary>Saved (on this PC, <see cref="Editor"/>): the item shows, selected, unless another editor opened meanwhile.</summary>
    public void Saved(ItemRef saved)
    {
        if (editor != null) return;
        selected = saved;
        pane = Pane.Item;
        auto = false;
        BuildList();
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>A Save this PC refused: <paramref name="e"/> again with what was typed and why, unless another editor opened meanwhile (then the banner says it).</summary>
    public void EditAgain(Editor e, string why)
    {
        if (editor != null) { model.Say(why); return; }
        editor = e;
        e.Refused(why);
        selected = e.Ref;
        pane = Pane.Edit;
        ShowPane();
        Layout(view.ActualWidth);
    }

    void ShowPane()
    {
        emptyDrawn = null; // EmptyPane says again what it drew
        // An earlier version belongs to its item: another item shown (the list's own pick, say) drops it.
        if (pane != Pane.Item || openVersion?.Item != selected) openVersion = null;
        // Leaving Settings → Add account mid sign-in (it isn't kept): the sign-in waiting for a security key ends too.
        if ((pane != Pane.Settings || settings == null) && !model.Locked && model.KeyPage != null) model.CancelKeyStep();
        UIElement content = pane switch
        {
            Pane.Item when selected != null => (detail = new ItemDetail(model, this, selected, openVersion is { } v && v.Item == selected ? v.At : null)).View,
            Pane.Edit when editor != null => editor.View,
            Pane.Settings => (settings ??= new SettingsPage(model, this, settingsOn)).View,
            // Drawn again (a check done, something merged), it stays where it was scrolled to.
            Pane.Watchtower => watchtower = WatchtowerPage.Build(model, this, watchtower is { IsLoaded: true } was ? WatchtowerPage.At(was) : watchAt is { } f ? (WatchtowerPage.Name(f), null) : null),
            Pane.Inbox => (inbox ??= new InboxPage(model)).View,
            Pane.Sharing => (sharing ??= new SharingPage(model, peopleOf)).View,
            Pane.Agents => (agents ??= new AgentsPage(model)).View,
            Pane.Many when picked.Count > 1 => ManyView(),
            _ => EmptyPane(),
        };
        // Anything but several selected ends the several, in the list too.
        if (pane != Pane.Many && picked.Count > 0) { picked = []; Reselect(); }
        if (pane == Pane.Many) manyBar.Child = Col(8, T(Lf("{n} items selected", ("n", picked.Count)), 14, semibold: true), ManyActions(HorizontalAlignment.Left));
        content = content.Detach(); // the settings page and the editor are kept across layouts
        // An earlier version has its own back arrow, to the item: no second one to the list.
        var back = VersionOpen ? null : BackButton();
        if (back == null || pane is Pane.None or Pane.Many) { detailPane.Child = content; NoMatchInList(); return; }
        var g = new Grid();
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        back.HorizontalAlignment = HorizontalAlignment.Left;
        back.Margin = new Thickness(8, 8, 0, 0);
        g.Children.Add(back);
        Grid.SetRow((FrameworkElement)content, 1);
        g.Children.Add(content);
        detailPane.Child = g;
        NoMatchInList();
    }

    /// <summary>
    /// A search that found nothing says so in the list when the item pane can't (one page at a time, or something open
    /// there), and only there: kept up as the pane or the window's width changes between redraws.
    /// </summary>
    void NoMatchInList()
    {
        if (model.Items.Length > 0 || model.Query.Length == 0) return;
        var want = narrow || pane != Pane.None;
        // Not built again when it's already right, which would take the keyboard off its New item.
        if (want != (listHost.Child != null)) listHost.Child = want ? NoMatch() : null;
    }

    /// <summary>The item pane with no item: a search that found nothing says so (UI.md "No empty item pane"); otherwise it's blank for the moment the list takes to select one.</summary>
    UIElement EmptyPane()
    {
        emptyDrawn = EmptyKey();
        return emptyDrawn.Length > 0 ? NoMatch() : new Grid();
    }

    /// <summary>Settings, on an account's page or its People when <paramref name="on"/> says so.</summary>
    public void ShowSettings(AccountRow? on = null)
    {
        if (AskFirst(() => ShowSettings(on))) { Sidebar(); return; }
        // No item stays selected behind it, so Ctrl+C copies nothing hidden.
        selected = null;
        auto = false;
        SelectRow(null);
        pane = Pane.Settings;
        settings = null;
        settingsOn = on;
        ShowPane();
        Sidebar(); // with it drawn: the page says which row is its own
        Layout(view.ActualWidth);
    }

    /// <summary>Watchtower, at the list of <paramref name="at"/> when an item's note asks for it.</summary>
    public void ShowWatchtower(Finding? at = null)
    {
        if (AskFirst(() => ShowWatchtower(at))) { Sidebar(); return; } // the sidebar's highlight back, should the discard be cancelled; Discard comes back here
        selected = null;
        auto = false;
        SelectRow(null);
        pane = Pane.Watchtower;
        watchAt = at;
        Sidebar();
        // Turned on earlier (a lock forgets what it found): check again.
        if (model.Store.BreachCheck && !(model.BreachChecked && model.SitesKnown)) model.CheckBreaches();
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>The Inbox, from a Windows notification.</summary>
    public void ShowInbox() => Show(Pane.Inbox);

    /// <summary>A vault's people, from the bar over its list.</summary>
    void ShowPeople(string account, string id) => Show(Pane.Sharing, (account, id));

    /// <summary>The Inbox, Vaults and sharing, or Agents, in the detail pane, opened afresh. No item stays selected, so Ctrl+C copies nothing hidden.</summary>
    void Show(Pane p, (string Account, string Id)? people = null)
    {
        if (AskFirst(() => Show(p, people))) { Sidebar(); return; }
        peopleOf = people;
        selected = null;
        editor = null;
        auto = false;
        SelectRow(null);
        (inbox, sharing, agents) = (null, null, null);
        pane = p;
        Sidebar();
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>New item: a grid of kinds, Login first, then the vaults' own templates, over <paramref name="at"/>; <paramref name="title"/> is the new item's.</summary>
    void PickKind(string? title = null, FrameworkElement? at = null)
    {
        if (model.Accounts.Length == 0) return;
        var grid = new GridView { SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true, MaxWidth = 420 };
        foreach (var k in Ffi.ItemKinds())
        {
            var tile = Col(6, Glyph(KindGlyph(k.Id), 22, P.Accent).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
                T(Lookup(k.Name), 12, wrap: true).Also(t => { t.TextAlignment = TextAlignment.Center; t.MaxLines = 2; }));
            tile.Width = 92;
            tile.Padding = new Thickness(4, 12, 4, 12);
            tile.Tag = k.Id;
            var item = new GridViewItem { Content = tile, Tag = k.Id };
            AutomationProperties.SetName(item, Lookup(k.Name));
            grid.Items.Add(item);
        }
        var flyout = new Flyout();
        var own = Col(4).Also(c => c.MaxWidth = 420);
        flyout.Content = Col(8, T(L("New item"), 18, semibold: true), grid, own);
        // A dialog can't be over the flyout: it's back, with what changed, once that closes.
        void Ask(Func<Task> dialog) { flyout.Hide(); Dialogs.Run(model, async () => { var e = model.Epoch; await dialog(); if (model.Epoch == e) PickKind(title, at); }); }
        var templates = model.Templates;
        if (templates.Length > 0) own.Children.Add(T(L("Your templates"), 14, semibold: true));
        foreach (var o in templates)
        {
            var t = o.Template;
            var words = Row(10, Glyph(KindGlyph(t.Kind, t.Icon), 18, P.Accent), Col(0, T(t.Name).Also(x => x.MaxLines = 2), Muted(Text.VaultName(o.Vault.Name), 12)));
            var pick = new Button { Content = words, HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Left, Background = null, BorderThickness = new Thickness(0) };
            AutomationProperties.SetName(pick, t.Name);
            pick.Click += (_, _) => { flyout.Hide(); NewItem(Ffi.ItemFromTemplate(t), title); };
            own.Children.Add(o.CanEdit
                ? Spread(pick, Icon(Symbol.Edit, Lf("Edit {title}", ("title", t.Name)), () => Ask(() => Templates.Edit(model, view.XamlRoot, o.Vault.AccountId, o.Vault.Id, t, isNew: false))),
                    Icon(Symbol.Delete, Lf("Delete {title}", ("title", t.Name)), () => Ask(() => Templates.Delete(model, view.XamlRoot, o))))
                : pick);
        }
        if (model.NewItemTarget() is var (a, v))
            own.Children.Add(Secondary(L("New template"), () => Ask(() => Templates.Edit(model, view.XamlRoot, a, v, Templates.Blank, isNew: true)), icon: Symbol.Add).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        grid.ItemClick += (_, e) => { flyout.Hide(); if (e.ClickedItem is FrameworkElement { Tag: string kind }) NewItem(kind, title); };
        flyout.ShowAt(at ?? (listTitle.Visibility == Visibility.Visible ? listTitle : vaultMenu));
        grid.Loaded += (_, _) => (grid.ContainerFromIndex(0) as GridViewItem)?.Focus(FocusState.Programmatic);
    }

    /// <summary>One consistent icon per item kind (Segoe Fluent Icons); <paramref name="icon"/> is the picture of the template it's from (<c>Ffi.TemplateIcons</c>), or "".</summary>
    public static string KindGlyph(string kind, string icon = "") => icon switch
    {
        "key" => "\uE8D7",
        "home" => "\uE80F",
        "heart" => "\uEB51",
        "star" => "\uE734",
        "people" => "\uE716",
        "phone" => "\uE717",
        "mail" => "\uE715",
        "calendar" => "\uE787",
        "clock" => "\uE823",
        "camera" => "\uE722",
        "computer" => "\uE7F8",
        "document" => "\uE8A5",
        "game" => "\uE7FC",
        "music" => "\uE8D6",
        "plane" => "\uE709",
        "place" => "\uE7B7",
        _ => OfKind(kind),
    };

    static string OfKind(string kind) => kind switch
    {
        "login" => "\uE774",
        "password" => "\uE8D7",
        "note" => "\uE70B",
        "card" => "\uE8C7",
        "identity" => "\uE77B",
        "document" => "\uE8A5",
        "ssh_key" => "\uE756",
        "api_credential" => "\uE943",
        "bank" => "\uE825",
        "database" => "\uE1D3",
        "server" => "\uE968",
        "wifi" => "\uE701",
        "passport" => "\uE709",
        "driver_license" => "\uE804",
        "membership" => "\uE8EC",
        "crypto_wallet" => "\uE8C7",
        "software_license" => "\uE83D",
        // Someone's own without a picture, or a kind newer than this app.
        _ => "\uF246",
    };

    // ----- Shortcuts: Ctrl in place of the Mac's ⌘ -----

    public bool Shortcut(VirtualKey key, VirtualKeyModifiers mods)
    {
        if (pane == Pane.Edit && editor != null && editor.Shortcut(key, mods)) return true;
        if (ShortcutKey(key, mods))
        {
            // Only Ctrl+Alt (AltGr) chords also make a character.
            if (mods.HasFlag(VirtualKeyModifiers.Control) && mods.HasFlag(VirtualKeyModifiers.Menu)) shortcutAt = Environment.TickCount64;
            return true;
        }
        return false;
    }

    /// <summary>When a shortcut last ran: the character its keys also make (AltGr+C's ć) isn't typed into the search.</summary>
    long shortcutAt;

    bool ShortcutKey(VirtualKey key, VirtualKeyModifiers mods)
    {
        var ctrl = mods.HasFlag(VirtualKeyModifiers.Control);
        var shift = mods.HasFlag(VirtualKeyModifiers.Shift);
        var alt = mods.HasFlag(VirtualKeyModifiers.Menu);
        var current = selected != null ? model.Summary(selected) : null;
        switch (key)
        {
            case VirtualKey.F when ctrl && !alt: // AltGr is Ctrl+Alt, and types letters on many keyboards
                search.Focus(FocusState.Keyboard);
                return true;
            case VirtualKey.N when ctrl && !alt:
                PickKind();
                return true;
            case VirtualKey.I when ctrl && !alt && !shift:
                Show(Pane.Inbox);
                return true;
            case (VirtualKey)188 when ctrl && !alt && !shift: // Ctrl+,
                ShowSettings();
                return true;
            case (VirtualKey)191 when ctrl && !alt: // Ctrl+? (and Ctrl+/) on US-style keyboards
            case VirtualKey.F1 when !ctrl && !alt && !shift:
                _ = ShowShortcuts();
                return true;
            case VirtualKey.L when ctrl && !alt: // AltGr+L types ł on Polish keyboards
                model.Lock();
                return true;
            case VirtualKey.F5:
            case VirtualKey.R when ctrl && !alt:
                model.SyncAll(asked: true);
                return true;
            case VirtualKey.E when ctrl && !alt && current != null:
                Edit(selected!);
                return true;
            // With an earlier version open, the copy shortcuts copy from it.
            case VirtualKey.C when ctrl && shift && !alt && current != null: // AltGr+Shift+C types a letter
                CopyShown("username");
                return true;
            // Not in a text field: AltGr is Ctrl+Alt, and AltGr+C types a letter on some keyboards (ć in Polish).
            case VirtualKey.C when ctrl && alt && (VersionOpen ? detail?.Shown is { Totp.Length: > 0 } : current is { HasTotp: true }) && !InTextField():
                CopyShown("totp");
                return true;
            // Ctrl+C copies the selected item's password unless text is selected in a field (that copy already ran).
            case VirtualKey.C when ctrl && !shift && !alt && current != null && !InTextField():
                CopyShown("password");
                return true;
            case VirtualKey.Escape when VersionOpen && !ctrl && !shift && !alt:
                CloseVersion();
                return true;
            // Every item the list shows (after a search, the matches), unless the keys go to a text field.
            case VirtualKey.A when ctrl && !shift && !alt && !InTextField() && SelectAll():
                return true;
            // Escape anywhere in the window goes back to one item.
            case VirtualKey.Escape when pane == Pane.Many && picked.Count > 1:
                ToOne();
                return true;
            case VirtualKey.Escape when narrow && pane != Pane.None && pane != Pane.Edit:
                Close();
                return true;
            case VirtualKey.Escape when model.Query.Length > 0 && pane is Pane.None or Pane.Item:
                SetSearch("");
                return true;
        }
        return false;
    }

    /// <summary>What the window's keys do (Ctrl+?, F1, and Keyboard Shortcuts in the main menu).</summary>
    async Task ShowShortcuts()
    {
        if (view.XamlRoot == null || Microsoft.UI.Xaml.Media.VisualTreeHelper.GetOpenPopupsForXamlRoot(view.XamlRoot).Any(p => p.Child is ContentDialog)) return;
        (string Group, (string Keys, string What)[] Rows)[] groups =
        [
            (L("Items"), [("Ctrl+F", L("Search (or just start typing)")), ("↑ ↓", L("Previous or next item")), ("Ctrl+N", L("New item")), ("Ctrl+E", L("Edit the item")),
                ("Ctrl+S", L("Save, in the editor")), ("Esc", L("Clear the search, or go back"))]),
            (L("Copy from the item"), [("Ctrl+C", L("Password")), ("Ctrl+Shift+C", L("Username")), ("Ctrl+Alt+C", L("One-time code"))]),
            ("Plaintext", [("Ctrl+I", L("Inbox")), ("F5, Ctrl+R", L("Sync now")), ("Ctrl+,", L("Settings")), ("Ctrl+?, F1", L("Keyboard shortcuts")), ("Ctrl+L", L("Lock"))]),
        ];
        var col = Col(6);
        foreach (var (group, rows) in groups)
        {
            col.Children.Add(Label(group).Also(l => l.Margin = new Thickness(0, col.Children.Count > 0 ? 12 : 0, 0, 2)));
            foreach (var (keys, what) in rows)
            {
                var k = T(keys, 13, P.Muted, mono: true, wrap: false);
                k.Margin = new Thickness(24, 0, 0, 0);
                col.Children.Add(Spread(T(what, 14), k).Also(g => AutomationProperties.SetName(g, $"{what}, {keys}")));
            }
        }
        var d = new ContentDialog { XamlRoot = view.XamlRoot, Title = L("Keyboard Shortcuts"), Content = new ScrollViewer { Content = col, MaxHeight = 480 }, CloseButtonText = L("Close") }.Localized();
        try { await d.ShowAsync(); } catch (Exception) { } // another dialog opened meanwhile
    }

    /// <summary>An earlier version of the open item is on screen in its place.</summary>
    bool VersionOpen => pane == Pane.Item && openVersion is { } o && o.Item == selected;

    /// <summary>Copy a field of what's on screen: the earlier version (nothing when it can't be read), or the item.</summary>
    void CopyShown(string which)
    {
        if (!VersionOpen) model.CopyField(selected!, which);
        else if (detail?.Shown is { } v) model.CopyField(v, which);
    }

    /// <summary>Ctrl+A: every item the list shows, when it shows and takes several.</summary>
    bool SelectAll()
    {
        if (list.SelectionMode != ListViewSelectionMode.Extended || listHost.Child != list || listPane.Visibility != Visibility.Visible) return false;
        MoreRows(int.MaxValue);
        list.SelectAll();
        return true;
    }

    bool InTextField() => FocusManager.GetFocusedElement(view.XamlRoot) is TextBox or PasswordBox or AutoSuggestBox or RichEditBox;
}

/// <summary>The edge between the item list and the item, with Windows' resize pointer over it.</summary>
sealed partial class ResizeEdge : Grid
{
    public ResizeEdge()
    {
        Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent);
        ProtectedCursor = Microsoft.UI.Input.InputSystemCursor.Create(Microsoft.UI.Input.InputSystemCursorShape.SizeWestEast);
    }
}
