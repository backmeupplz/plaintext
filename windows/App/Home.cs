using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using uniffi.plaintext_ffi;
using Windows.System;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// The vaults, in three panes when the window is wide (sidebar: vaults; list; detail), two when it's medium (the
/// sidebar becomes a menu over the list) and one when it's narrow (the detail covers the list, with Back).
/// </summary>
sealed class HomeScreen : IScreen
{
    readonly Model model;
    readonly Grid view = new();
    readonly Border sidebar = new() { Width = 248, Padding = new Thickness(8, 12, 8, 12) };
    readonly Grid listPane = new() { Width = 340 };
    readonly Border detailPane = new();
    readonly ListView sideList = new() { SelectionMode = ListViewSelectionMode.Single };
    readonly ListView list = new() { SelectionMode = ListViewSelectionMode.Single, Padding = new Thickness(0, 0, 0, 24) };
    readonly AutoSuggestBox search = new() { PlaceholderText = "Search", QueryIcon = new SymbolIcon(Symbol.Find), Margin = new Thickness(12, 4, 12, 8) };
    readonly TextBlock listTitle = T("All items", 20, semibold: true, wrap: false);
    readonly DropDownButton vaultMenu = new() { Visibility = Visibility.Collapsed };
    readonly Button vaultMore = Icon(Symbol.More, "Vault actions", () => { });
    readonly ProgressRing syncing = new() { IsActive = true, Width = 16, Height = 16, Visibility = Visibility.Collapsed };
    readonly Border listHost = new();

    enum Pane { None, Item, Edit, Settings, Watchtower, Inbox, Sharing, Agents }
    Pane pane;
    ItemRef? selected;
    Editor? editor;
    SettingsPage? settings;
    InboxPage? inbox;
    SharingPage? sharing;
    AgentsPage? agents;
    ItemDetail? detail;
    int shownVersion = -1;
    bool shownDark = P.Dark;
    bool narrow, wide;
    bool updatingList;

    public HomeScreen(Model model)
    {
        this.model = model;
        view.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        view.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        view.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Grid.SetColumn(listPane, 1);
        Grid.SetColumn(detailPane, 2);
        view.Children.Add(sidebar);
        view.Children.Add(listPane);
        view.Children.Add(detailPane);
        sidebar.Background = P.Surface;
        listPane.Background = P.Bg;
        detailPane.Background = P.Bg;
        listPane.BorderBrush = P.Line;
        listPane.BorderThickness = new Thickness(1, 0, 1, 0);

        // The list: title (or the vault menu), search, items.
        var add = Icon(Symbol.Add, "New item (Ctrl+N)", () => PickKind(), P.Accent);
        listPane.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        listPane.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        listPane.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        var header = Spread(Row(8, vaultMenu, listTitle).Also(r => r.VerticalAlignment = VerticalAlignment.Center), syncing, vaultMore, add);
        header.Margin = new Thickness(16, 12, 8, 0);
        listPane.Children.Add(header);
        Grid.SetRow(search, 1);
        listPane.Children.Add(search);
        Grid.SetRow(listHost, 2);
        listPane.Children.Add(listHost);
        AutomationProperties.SetName(search, "Search");
        AutomationProperties.SetName(list, "Items");
        AutomationProperties.SetName(sideList, "Vaults");
        search.TextChanged += (_, e) => { if (e.Reason == AutoSuggestionBoxTextChangeReason.UserInput) model.SetQuery(search.Text); };
        search.KeyDown += (_, e) => { if (e.Key == VirtualKey.Down && list.Items.Count > 0) { list.Focus(FocusState.Keyboard); e.Handled = true; } };
        list.SelectionChanged += (_, _) =>
        {
            if (updatingList || list.SelectedItem is not ListViewItem { Tag: ItemSummary s }) return;
            Open(new ItemRef(s.AccountId, s.VaultId, s.Id));
        };
        sideList.SelectionChanged += (_, _) =>
        {
            if (updatingList || sideList.SelectedItem is not ListViewItem { Tag: Filter f }) return;
            model.SetFilter(f);
        };
        view.SizeChanged += (_, e) => Layout(e.NewSize.Width);
        view.Loaded += (_, _) => search.Focus(FocusState.Programmatic);
        Refresh();
    }

    public UIElement View => view;

    void Layout(double width)
    {
        var was = narrow;
        narrow = width < 720;
        wide = width >= 1080;
        sidebar.Visibility = wide ? Visibility.Visible : Visibility.Collapsed;
        vaultMenu.Visibility = wide ? Visibility.Collapsed : Visibility.Visible;
        listTitle.Visibility = wide ? Visibility.Visible : Visibility.Collapsed;
        var detailOpen = pane != Pane.None;
        listPane.Width = narrow ? double.NaN : 340;
        listPane.Visibility = narrow && detailOpen ? Visibility.Collapsed : Visibility.Visible;
        detailPane.Visibility = narrow && !detailOpen ? Visibility.Collapsed : Visibility.Visible;
        Grid.SetColumnSpan(listPane, narrow ? 2 : 1);
        if (narrow) Grid.SetColumn(detailPane, 1); else Grid.SetColumn(detailPane, 2);
        Grid.SetColumnSpan(detailPane, narrow ? 2 : 1);
        // Back appears in narrow windows. Not on every resize: that would take a page down and up again (an account page
        // reading its devices, the camera on the sign-in step).
        if (narrow != was || detailPane.Child == null) ShowPane();
    }

    /// <summary>Back, in a narrow window, to the list.</summary>
    Button? BackButton() => narrow ? Icon(Symbol.Back, "Back", () => Close()) : null;

    public void Refresh()
    {
        sidebar.Child = Sidebar();
        BuildVaultMenu();
        listTitle.Text = FilterName(model.Filter);
        vaultMore.Flyout = model.Filter is Filter.Vault fv && model.Vault(fv.Account, fv.Id) is { } shownVault ? Dialogs.VaultActions(model, () => view.XamlRoot, shownVault) : null;
        vaultMore.Visibility = vaultMore.Flyout != null ? Visibility.Visible : Visibility.Collapsed;
        syncing.Visibility = model.Syncing ? Visibility.Visible : Visibility.Collapsed;
        BuildList();
        // A light/dark switch redraws the open item too (its monogram's colors are made for the theme).
        if (model.Version != shownVersion || shownDark != P.Dark)
        {
            shownVersion = model.Version;
            shownDark = P.Dark;
            // An item of a vault that's gone (left, or its account signed out) closes with it.
            if (pane == Pane.Item && selected != null && model.Vault(selected.Account, selected.Vault) == null) { selected = null; pane = Pane.None; ShowPane(); Layout(view.ActualWidth); }
            // An open item is drawn again from Rust; one that's gone closes. The editor keeps what's typed.
            if (pane is Pane.Item or Pane.Watchtower) ShowPane();
        }
        if (pane == Pane.Settings) settings?.Refresh();
        if (pane == Pane.Inbox) inbox?.Refresh();
        if (pane == Pane.Sharing) sharing?.Refresh();
        if (pane == Pane.Agents) agents?.Refresh();
    }

    string FilterName(Filter f) => f switch
    {
        Filter.Favorites => "Favorites",
        Filter.Archive => "Archive",
        Filter.Trash => "Recently Deleted",
        Filter.Vault v => model.Vault(v.Account, v.Id) is { } x ? (x.Name.Length == 0 ? "Untitled vault" : x.Name) : "Vault",
        _ => "All items",
    };

    /// <summary>The vault picker: All items, Favorites, each account's vaults, Archive, Recently Deleted.</summary>
    IEnumerable<(Filter? Filter, string Name, string Glyph, string? Detail)> Filters()
    {
        yield return (new Filter.All(), "All items", "\uE8D7", null);
        yield return (new Filter.Favorites(), "Favorites", "\uE734", null);
        foreach (var a in model.Accounts)
        {
            if (model.Accounts.Length > 1) yield return (null, Text.AccountLabel(a.Server, a.Username), "", null);
            foreach (var v in model.Vaults.Where(v => v.AccountId == a.Id))
                yield return (new Filter.Vault(v.AccountId, v.Id), v.Name.Length == 0 ? "Untitled vault" : v.Name, v.Members.Length > 1 ? "\uE716" : "\uE72E", v.ItemCount.ToString());
        }
        yield return (new Filter.Archive(), "Archive", "\uE7B8", null);
        yield return (new Filter.Trash(), "Recently Deleted", "\uE74D", null);
    }

    UIElement Sidebar()
    {
        updatingList = true;
        sideList.Items.Clear();
        foreach (var (f, name, glyph, count) in Filters())
        {
            if (f == null)
            {
                sideList.Items.Add(new ListViewItem { Content = Label(name), IsEnabled = false, MinHeight = 28, Padding = new Thickness(12, 8, 12, 0) });
                continue;
            }
            var row = Spread(Row(12, Glyph(glyph, 16, P.Accent), T(name, 14, wrap: false)), count == null ? null : Muted(count, 12));
            var item = new ListViewItem { Content = row, Tag = f, MinHeight = 40, HorizontalContentAlignment = HorizontalAlignment.Stretch };
            AutomationProperties.SetName(item, name);
            if (f is Filter.Vault fv && model.Vault(fv.Account, fv.Id) is { } v) item.ContextFlyout = Dialogs.VaultActions(model, () => view.XamlRoot, v);
            sideList.Items.Add(item);
            if (f == model.Filter) sideList.SelectedItem = item;
        }
        updatingList = false;
        var newVaultRow = NavButton("\uE710", "New vault", () => Dialogs.Run(model, () => Dialogs.NewVault(model, view.XamlRoot)));
        // Findings in the warning color (the Inbox's count is news, in the accent), named for what they count.
        var watchRow = NavButton("\uEA18", "Watchtower", ShowWatchtower, model.Watch.Length > 0 ? model.Watch.Length.ToString() : null, P.Warn, Text.Count(model.Watch.Length, "item to check", "items to check"));
        var inboxCount = model.InboxCount;
        var inboxRow = NavButton("\uE715", "Inbox", () => Show(Pane.Inbox), inboxCount > 0 ? inboxCount.ToString() : null);
        var sharingRow = NavButton("\uE716", "Vaults and sharing", () => Show(Pane.Sharing));
        var agentsRow = NavButton("\uE99A", "Agents", () => Show(Pane.Agents));
        var settingsRow = NavButton("\uE713", "Settings", ShowSettings);
        var lockRow = NavButton("\uE72E", "Lock (Ctrl+L)", model.Lock);
        var feedbackRow = NavButton("\uED15", "Feedback", () => Feedback.Send(model));
        var g = new Grid();
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.Children.Add(Wordmark(22).Also(w => w.Margin = new Thickness(12, 4, 0, 16)));
        Grid.SetRow(sideList, 1);
        g.Children.Add(sideList.Detach());
        var bottom = Col(2, newVaultRow, watchRow, inboxRow, sharingRow, agentsRow, settingsRow, feedbackRow, lockRow);
        Grid.SetRow(bottom, 2);
        g.Children.Add(bottom);
        return g;
    }

    static Button NavButton(string glyph, string name, Action onClick, string? count = null, Microsoft.UI.Xaml.Media.Brush? countColor = null, string? countName = null)
    {
        var b = new Button
        {
            Content = Spread(Row(12, Glyph(glyph, 16, P.Muted), T(name, 14)), count == null ? null : T(count, 12, countColor ?? P.Accent, semibold: true).Also(t => t.VerticalAlignment = VerticalAlignment.Center)),
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
            BorderThickness = new Thickness(0),
            Padding = new Thickness(12, 10, 12, 10),
        };
        AutomationProperties.SetName(b, count == null ? name : $"{name}, {countName ?? count}");
        b.Click += (_, _) => onClick();
        return b;
    }

    void BuildVaultMenu()
    {
        var menu = new MenuFlyout();
        foreach (var (f, name, glyph, count) in Filters())
        {
            if (f == null) { menu.Items.Add(new MenuFlyoutSeparator()); continue; }
            var i = new MenuFlyoutItem { Text = count == null ? name : $"{name} ({count})", Icon = new FontIcon { Glyph = glyph } };
            i.Click += (_, _) => model.SetFilter(f);
            menu.Items.Add(i);
        }
        menu.Items.Add(new MenuFlyoutSeparator());
        var nv = new MenuFlyoutItem { Text = "New vault…", Icon = new FontIcon { Glyph = "\uE710" } };
        nv.Click += (_, _) => Dialogs.Run(model, () => Dialogs.NewVault(model, view.XamlRoot));
        menu.Items.Add(nv);
        var wt = new MenuFlyoutItem { Text = model.Watch.Length > 0 ? $"Watchtower ({model.Watch.Length})" : "Watchtower", Icon = new FontIcon { Glyph = "\uEA18" } };
        wt.Click += (_, _) => ShowWatchtower();
        menu.Items.Add(wt);
        var unread = model.InboxCount;
        foreach (var (text, glyph, p) in new[] { (unread > 0 ? $"Inbox ({unread})" : "Inbox", "\uE715", Pane.Inbox), ("Vaults and sharing", "\uE716", Pane.Sharing), ("Agents", "\uE99A", Pane.Agents) })
        {
            var i = new MenuFlyoutItem { Text = text, Icon = new FontIcon { Glyph = glyph } };
            i.Click += (_, _) => Show(p);
            menu.Items.Add(i);
        }
        var s = new MenuFlyoutItem { Text = "Settings", Icon = new FontIcon { Glyph = "\uE713" } };
        s.Click += (_, _) => ShowSettings();
        menu.Items.Add(s);
        var fb = new MenuFlyoutItem { Text = "Send feedback…", Icon = new FontIcon { Glyph = "\uED15" } };
        fb.Click += (_, _) => Feedback.Send(model);
        menu.Items.Add(fb);
        var l = new MenuFlyoutItem { Text = "Lock", Icon = new FontIcon { Glyph = "\uE72E" } };
        l.Click += (_, _) => model.Lock();
        menu.Items.Add(l);
        vaultMenu.Content = T(FilterName(model.Filter), 18, semibold: true, wrap: false);
        vaultMenu.Flyout = menu;
        AutomationProperties.SetName(vaultMenu, "Choose vault");
    }

    void BuildList()
    {
        updatingList = true;
        list.Items.Clear();
        var items = model.Items;
        if (items.Length == 0)
        {
            listHost.Child = EmptyList();
            updatingList = false;
            return;
        }
        listHost.Child = list;
        var favorites = model.Filter is Filter.Favorites or Filter.Trash || model.Store.SortRecent ? [] : items.Where(i => i.Favorite).ToArray();
        void Section(string name) => list.Items.Add(new ListViewItem { Content = Label(name), IsEnabled = false, MinHeight = 28, Padding = new Thickness(16, 12, 16, 4) });
        if (favorites.Length > 0) Section("Favorites");
        // ponytail: rows are made up front (no virtualization); fine for thousands of items, a data template if more.
        foreach (var s in favorites) list.Items.Add(ItemRow(s));
        if (favorites.Length > 0) Section("All items");
        foreach (var s in items.Where(i => !favorites.Contains(i))) list.Items.Add(ItemRow(s));
        if (model.Filter is Filter.Trash) list.Items.Add(new ListViewItem { Content = Muted(TrashNote, 12), IsEnabled = false, Padding = new Thickness(16) });
        if (selected != null) list.SelectedItem = list.Items.OfType<ListViewItem>().FirstOrDefault(i => i.Tag is ItemSummary s && Is(s, selected));
        updatingList = false;
    }

    const string TrashNote = "Deleted items stay here for 30 days, then they're deleted for good.";

    static bool Is(ItemSummary s, ItemRef r) => s.AccountId == r.Account && s.VaultId == r.Vault && s.Id == r.Item;

    UIElement EmptyList()
    {
        string glyph, text;
        UIElement? actions = null;
        if (model.Query.Length == 0 && model.Filter is Filter.All)
        {
            glyph = "\uE8D7";
            text = "Add your first login, or import from 1Password or Bitwarden.";
            actions = Col(10, Primary("Add a login", () => NewItem("login")), Secondary("Import", () => Dialogs.Run(model, () => Dialogs.Import(model, view.XamlRoot))));
        }
        else if (model.Query.Length == 0 && model.Filter is Filter.Trash) (glyph, text) = ("\uE74D", TrashNote);
        else (glyph, text) = ("\uE721", model.Query.Length == 0 ? "Nothing here yet." : $"Nothing matches “{model.Query}”.");
        var col = Col(16, Glyph(glyph, 40, P.Muted).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
            T(text, 14, P.Muted).Also(t => t.TextAlignment = TextAlignment.Center), actions);
        col.VerticalAlignment = VerticalAlignment.Center;
        col.Margin = new Thickness(24);
        col.MaxWidth = 280;
        return col;
    }

    /// <summary>A row: monogram, title, secondary line; right-click for the quick actions, a copy button on hover.</summary>
    ListViewItem ItemRow(ItemSummary s)
    {
        var r = new ItemRef(s.AccountId, s.VaultId, s.Id);
        var multi = model.Accounts.Length > 1 || model.Vaults.Length > 1;
        var secondary = model.Filter is Filter.Vault || !multi ? s.Subtitle : string.Join(" · ", new[] { s.Subtitle, s.VaultName }.Where(x => x.Length > 0));
        var title = Row(4, T(Text.Untitled(s.Title), 14, semibold: true, wrap: false),
            s.Favorite ? Glyph("\uE735", 12, new Microsoft.UI.Xaml.Media.SolidColorBrush(Windows.UI.Color.FromArgb(255, 0xE0, 0xA8, 0))).Also(g => AutomationProperties.SetName(g, "Favorite")) : null);
        var text = Col(2, title, secondary.Length > 0 ? T(secondary, 13, P.Muted, wrap: false) : null);
        text.VerticalAlignment = VerticalAlignment.Center;
        var copy = s.HasPassword ? Icon(Symbol.Copy, "Copy password", () => model.CopyField(r, "password"), P.Accent) : null;
        if (copy != null) copy.Opacity = 0;
        var row = Spread(Row(12, Monogram(s.Title), text), copy);
        var item = new ListViewItem { Content = row, Tag = s, MinHeight = 60, HorizontalContentAlignment = HorizontalAlignment.Stretch, Padding = new Thickness(16, 6, 8, 6) };
        AutomationProperties.SetName(item, Text.Untitled(s.Title) + (secondary.Length > 0 ? ", " + secondary : ""));
        if (copy != null)
        {
            item.PointerEntered += (_, _) => copy.Opacity = 1;
            item.PointerExited += (_, _) => copy.Opacity = 0;
            item.GotFocus += (_, _) => copy.Opacity = 1;
            item.LostFocus += (_, _) => copy.Opacity = 0;
        }
        item.ContextFlyout = Actions(s, r);
        return item;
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
        if (s.HasUsername) Add("Copy username", () => model.CopyField(r, "username"), "Ctrl+Shift+C");
        if (s.HasPassword) Add("Copy password", () => model.CopyField(r, "password"), "Ctrl+C");
        if (s.HasTotp) Add("Copy one-time code", () => model.CopyField(r, "totp"), "Ctrl+Alt+C");
        if (m.Items.Count > 0) m.Items.Add(new MenuFlyoutSeparator());
        var flagging = model.Running.Contains("flags/" + r.Key);
        if (s.Trashed > 0)
        {
            if (model.CanWrite(r.Account, r.Vault))
            {
                Add("Restore", () => model.Restore(r));
                Add("Delete for good", () => _ = DeleteForGood(s, r), danger: true);
            }
        }
        else
        {
            Add(s.Favorite ? "Remove from Favorites" : "Add to Favorites", () => model.SetFlags(r, !s.Favorite, s.Archived), enabled: !flagging);
            if (model.CanWrite(r.Account, r.Vault))
            {
                Add(s.Archived ? "Unarchive" : "Archive", () => model.SetFlags(r, s.Favorite, !s.Archived), enabled: !flagging);
                Add("Edit", () => Edit(r), "Ctrl+E");
                Add("Move to vault…", () => Dialogs.Run(model, () => Move(r)));
                void Delete() => model.Delete(r, s.Title, () => Gone(r, null));
                Add("Delete", () => { if (!AskFirst(r, Delete)) Delete(); }, danger: true);
            }
        }
        return m;
    }

    public async Task DeleteForGood(ItemSummary s, ItemRef r)
    {
        if (await Confirm(view.XamlRoot, $"Delete {Text.Untitled(s.Title)} for good?", "It's gone from every device, with its attachments and history. This can't be undone.", "Delete for good"))
        {
            Gone(r, null);
            model.DeleteForGood(r);
        }
    }

    // ----- The detail pane -----

    /// <summary>Leaving the editor with changes asks first; on Discard, <paramref name="then"/> runs again.</summary>
    bool AskFirst(Action then)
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
        selected = r;
        pane = Pane.Item;
        detail = null;
        ShowPane();
        Layout(view.ActualWidth);
    }

    public void Close()
    {
        if (AskFirst(Close)) return;
        selected = null;
        pane = Pane.None;
        editor = null;
        list.SelectedItem = null;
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

    public void NewItem(string kind)
    {
        if (model.NewItemTarget() is not var (a, v)) { model.Say("There's no vault you can add items to yet."); return; }
        if (AskFirst(() => NewItem(kind))) return;
        var data = Ffi.ItemTemplate(kind);
        if (kind is "login" or "password") data = data with { Password = GenOptions.For(model.Store, GenScope.Item, prefill: true) };
        editor = new Editor(model, this, a, v, null, data);
        pane = Pane.Edit;
        list.SelectedItem = null;
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>Being deleted or moved: Edit doesn't open it meanwhile, or Gone would drop the changes without asking.</summary>
    public bool Leaving(ItemRef r) => model.Running.Contains("delete/" + r.Key) || model.Running.Contains("move/" + r.Key);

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
        ShowPane();
        BuildList();
        Layout(view.ActualWidth);
    }

    /// <summary>The editor saved or was closed: back to the item (or nothing, for a new one that wasn't saved).</summary>
    public void EditorClosed(ItemRef? saved)
    {
        editor = null;
        if (saved != null) { selected = saved; pane = Pane.Item; BuildList(); }
        else pane = selected != null ? Pane.Item : Pane.None;
        ShowPane();
        Layout(view.ActualWidth);
    }

    void ShowPane()
    {
        // Leaving Settings → Add account mid sign-in (it isn't kept): the sign-in waiting for a security key ends too.
        if ((pane != Pane.Settings || settings == null) && !model.Locked && model.KeyPage != null) model.CancelKeyStep();
        UIElement content = pane switch
        {
            Pane.Item when selected != null => (detail = new ItemDetail(model, this, selected)).View,
            Pane.Edit when editor != null => editor.View,
            Pane.Settings => (settings ??= new SettingsPage(model, this)).View,
            Pane.Watchtower => WatchtowerPage.Build(model, this),
            Pane.Inbox => (inbox ??= new InboxPage(model)).View,
            Pane.Sharing => (sharing ??= new SharingPage(model)).View,
            Pane.Agents => (agents ??= new AgentsPage(model)).View,
            _ => NothingOpen(),
        };
        content.Detach(); // the settings page and the editor are kept across layouts
        var back = BackButton();
        if (back == null || pane == Pane.None) { detailPane.Child = content; return; }
        var g = new Grid();
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        back.HorizontalAlignment = HorizontalAlignment.Left;
        back.Margin = new Thickness(8, 8, 0, 0);
        g.Children.Add(back);
        Grid.SetRow((FrameworkElement)content, 1);
        g.Children.Add(content);
        detailPane.Child = g;
    }

    UIElement NothingOpen() => new Grid
    {
        Children = { Col(12, Glyph("\uE8D7", 48, P.Line).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center), Muted("Pick an item to see it here.").Also(t => t.HorizontalAlignment = HorizontalAlignment.Center)).Also(c => c.VerticalAlignment = VerticalAlignment.Center) },
    };

    public void ShowSettings()
    {
        if (AskFirst(ShowSettings)) return;
        pane = Pane.Settings;
        settings = null;
        ShowPane();
        Layout(view.ActualWidth);
    }

    public void ShowWatchtower()
    {
        if (AskFirst(ShowWatchtower)) return;
        selected = null;
        list.SelectedItem = null;
        pane = Pane.Watchtower;
        // Turned on earlier (a lock forgets what it found): check again.
        if (model.Store.BreachCheck && !model.BreachChecked) model.CheckBreaches();
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>The Inbox, Vaults and sharing, or Agents, in the detail pane, opened afresh. No item stays selected, so Ctrl+C copies nothing hidden.</summary>
    void Show(Pane p)
    {
        if (AskFirst(() => Show(p))) return;
        selected = null;
        editor = null;
        list.SelectedItem = null;
        (inbox, sharing, agents) = (null, null, null);
        pane = p;
        ShowPane();
        Layout(view.ActualWidth);
    }

    /// <summary>New item: a grid of kinds, Login first.</summary>
    void PickKind()
    {
        if (model.Accounts.Length == 0) return;
        var grid = new GridView { SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true, MaxWidth = 420 };
        foreach (var k in Ffi.ItemKinds())
        {
            var tile = Col(6, Glyph(KindGlyph(k.Id), 22, P.Accent).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
                T(k.Name, 12, wrap: true).Also(t => { t.TextAlignment = TextAlignment.Center; t.MaxLines = 2; }));
            tile.Width = 92;
            tile.Padding = new Thickness(4, 12, 4, 12);
            tile.Tag = k.Id;
            var item = new GridViewItem { Content = tile, Tag = k.Id };
            AutomationProperties.SetName(item, k.Name);
            grid.Items.Add(item);
        }
        var flyout = new Flyout { Content = Col(8, T("New item", 18, semibold: true), grid) };
        grid.ItemClick += (_, e) => { flyout.Hide(); if (e.ClickedItem is FrameworkElement { Tag: string kind }) NewItem(kind); };
        flyout.ShowAt(listTitle.Visibility == Visibility.Visible ? listTitle : vaultMenu);
        grid.Loaded += (_, _) => (grid.ContainerFromIndex(0) as GridViewItem)?.Focus(FocusState.Programmatic);
    }

    /// <summary>One consistent icon per item kind (Segoe Fluent Icons).</summary>
    public static string KindGlyph(string kind) => kind switch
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
        _ => "\uE8D7",
    };

    // ----- Shortcuts: Ctrl in place of the Mac's ⌘ -----

    public bool Shortcut(VirtualKey key, VirtualKeyModifiers mods)
    {
        if (pane == Pane.Edit && editor != null && editor.Shortcut(key, mods)) return true;
        var ctrl = mods.HasFlag(VirtualKeyModifiers.Control);
        var shift = mods.HasFlag(VirtualKeyModifiers.Shift);
        var alt = mods.HasFlag(VirtualKeyModifiers.Menu);
        var current = selected != null ? model.Summary(selected) : null;
        switch (key)
        {
            case VirtualKey.F when ctrl:
                search.Focus(FocusState.Keyboard);
                return true;
            case VirtualKey.N when ctrl:
                PickKind();
                return true;
            case VirtualKey.I when ctrl && !alt && !shift:
                Show(Pane.Inbox);
                return true;
            case VirtualKey.L when ctrl && !alt: // AltGr+L types ł on Polish keyboards
                model.Lock();
                return true;
            case VirtualKey.F5:
            case VirtualKey.R when ctrl && !alt:
                model.SyncAll(asked: true);
                return true;
            case VirtualKey.E when ctrl && current != null:
                Edit(selected!);
                return true;
            case VirtualKey.C when ctrl && shift && !alt && current != null: // AltGr+Shift+C types a letter
                model.CopyField(selected!, "username");
                return true;
            // Not in a text field: AltGr is Ctrl+Alt, and AltGr+C types a letter on some keyboards (ć in Polish).
            case VirtualKey.C when ctrl && alt && current is { HasTotp: true } && !InTextField():
                model.CopyField(selected!, "totp");
                return true;
            // Ctrl+C copies the selected item's password unless text is selected in a field (that copy already ran).
            case VirtualKey.C when ctrl && !shift && !alt && current != null && !InTextField():
                model.CopyField(selected!, "password");
                return true;
            case VirtualKey.Escape when narrow && pane != Pane.None && pane != Pane.Edit:
                Close();
                return true;
        }
        return false;
    }

    bool InTextField() => FocusManager.GetFocusedElement(view.XamlRoot) is TextBox or PasswordBox or AutoSuggestBox or RichEditBox;
}
