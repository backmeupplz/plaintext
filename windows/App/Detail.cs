using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// One item: title with monogram, vault and kind, its fields as rows (label above value; secrets as dots with reveal,
/// large type and copy), the one-time code with its countdown, Watchtower's notes, passkeys, password history and
/// History, what each save changed. An earlier version opens read-only in the item's place, with Restore….
/// </summary>
sealed class ItemDetail
{
    public readonly UIElement View;
    readonly Model model;
    readonly HomeScreen home;
    readonly ItemRef r;
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromSeconds(1) };
    /// <summary>What the copy shortcuts copy from: the item, or the earlier version open in its place.</summary>
    public ItemData? Shown { get; }

    /// <summary>The item, or with <paramref name="versionAt"/> its version saved then (the item when that's gone).</summary>
    public ItemDetail(Model model, HomeScreen home, ItemRef r, ulong? versionAt = null)
    {
        this.model = model;
        this.home = home;
        this.r = r;
        var data = model.Item(r);
        Shown = data;
        if (data == null)
        {
            View = new Grid { Children = { Muted(L("This item is no longer here.")).Also(t => { t.HorizontalAlignment = HorizontalAlignment.Center; t.VerticalAlignment = VerticalAlignment.Center; }) } };
            return;
        }
        if (versionAt is ulong at)
        {
            var index = Array.FindIndex(data.History, v => v.Updated == at);
            if (index >= 0)
            {
                (View, Shown) = VersionPage(data, index, at);
                return;
            }
            home.VersionGone();
        }
        var vault = model.Vault(r.Account, r.Vault);
        var canWrite = model.CanWrite(r.Account, r.Vault);
        var trashed = data.Trashed > 0;
        var canEdit = canWrite && !trashed;
        var flagging = model.Running.Contains("flags/" + r.Key);
        var title = data.Title;

        // Actions: Edit, Favorite, and the rest in a menu.
        var actions = Row(4);
        if (trashed)
        {
            if (canWrite)
            {
                actions.Children.Add(Secondary(L("Restore"), () => model.Restore(r)).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
                actions.Children.Add(Secondary(L("Delete for good"), () => { if (model.Summary(r) is { } s) _ = home.DeleteForGood(s, r); }).Also(b => { b.Foreground = P.Danger; b.HorizontalAlignment = HorizontalAlignment.Left; }));
            }
        }
        else
        {
            actions.Children.Add(Icon(data.Favorite ? Symbol.SolidStar : Symbol.OutlineStar, data.Favorite ? L("Remove from Favorites") : L("Add to Favorites"),
                () => model.SetFlags(r, !data.Favorite, data.Archived), data.Favorite ? new Microsoft.UI.Xaml.Media.SolidColorBrush(Windows.UI.Color.FromArgb(255, 0xE0, 0xA8, 0)) : null).Also(b => b.IsEnabled = !flagging));
            if (canEdit) actions.Children.Add(Icon(Symbol.Edit, Lf("Edit ({keys})", ("keys", "Ctrl+E")), () => home.Edit(r)));
            actions.Children.Add(Icon(Symbol.Share, L("Share"), () => _ = ShareItem.Show(model, View!.XamlRoot, r, title)));
            var more = new MenuFlyout();
            var link = new MenuFlyoutItem { Text = L("Copy item link"), Icon = new SymbolIcon(Symbol.Link) };
            link.Click += (_, _) => model.CopyLink(r);
            more.Items.Add(link);
            // Its fields, never what's in them, to change and save: in its own vault when it can be, else where new items go.
            if ((canEdit ? (r.Account, r.Vault) : model.NewItemTarget()) is var (ta, tv))
            {
                var template = new MenuFlyoutItem { Text = L("Save as template"), Icon = new FontIcon { Glyph = HomeScreen.KindGlyph("", "") } };
                template.Click += (_, _) => Dialogs.Run(model, () => Templates.Edit(model, View!.XamlRoot, ta, tv, Ffi.TemplateFromItem(data), isNew: true));
                more.Items.Add(template);
            }
            if (canEdit)
            {
                var archive = new MenuFlyoutItem { Text = data.Archived ? L("Unarchive") : L("Archive"), IsEnabled = !flagging, Icon = new FontIcon { Glyph = "\uE7B8" } };
                archive.Click += (_, _) => model.SetFlags(r, data.Favorite, !data.Archived);
                var move = new MenuFlyoutItem { Text = L("Move to vault…"), Icon = new SymbolIcon(Symbol.MoveToFolder) };
                move.Click += (_, _) => Dialogs.Run(model, () => home.Move(r));
                var delete = new MenuFlyoutItem { Text = L("Delete"), Foreground = P.Danger, Icon = new FontIcon { Glyph = "\uE74D" } };
                delete.Click += (_, _) => model.Delete(r, data.Title, () => home.Gone(r, null));
                more.Items.Add(archive);
                more.Items.Add(move);
                more.Items.Add(delete);
            }
            var moreButton = Icon(Symbol.More, L("More actions"), () => { });
            moreButton.Flyout = more;
            actions.Children.Add(moreButton);
        }

        var col = Col(12);
        col.Children.Add(Spread(Row(14, Icons.Tile(model, data.Title, Ffi.ItemBrand(data.Title, data.Urls, data.Kind, data.Sections), r.Account, Icons.Host(model, r.Account, r.Vault, data.Urls), 56, first: true), Col(2,
            T(Text.Untitled(data.Title), 22, semibold: true),
            Muted(string.Join(" · ", new[] { vault?.Name is { Length: > 0 } vn ? Text.VaultName(vn) : null, Text.KindName(data.Kind) }.Where(x => !string.IsNullOrEmpty(x)))))
            .Also(c => c.VerticalAlignment = VerticalAlignment.Center)), actions.Also(a => a.VerticalAlignment = VerticalAlignment.Center)));
        if (trashed) col.Children.Add(Muted(Lf("Deleted {date}. It’s deleted for good 30 days after that.", ("date", Text.Date(data.Trashed)))));
        var watch = model.Watch.FirstOrDefault(w => w.AccountId == r.Account && w.VaultId == r.Vault && w.Id == r.Item);
        ulong? breaches = model.Breached.TryGetValue(r.Key, out var n) ? n : null;
        if (watch != null || breaches != null) col.Children.Add(WatchNotes(watch, breaches, canEdit, data.Title));

        Fields(data, col);
        if (model.Core.RelatedItems(r.Account, r.Vault, r.Item) is var related && (related.Length > 0 || canEdit)) col.Children.Add(Related(related, canEdit));
        if (data.Files.Length > 0 || canEdit) col.Children.Add(Attachments(data, canEdit));
        PasskeyList(canEdit, col);
        if (data.PasswordHistory.Length > 0)
        {
            col.Children.Add(Label(L("Password history")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var g = Group();
            foreach (var p in data.PasswordHistory) g.Children.Add(FieldRow(Text.Date(p.Changed), p.Password, secret: true, mono: true, large: false));
            col.Children.Add(Card(g, 4));
        }
        History(data, col);
        col.Children.Add(Muted(Lf("Created {created} · Updated {updated}", ("created", Text.Date(data.Created)), ("updated", Text.Date(data.Updated))), 12).Also(t => t.Margin = new Thickness(0, 12, 0, 24)));
        var page = Ui.Page(col, 760);
        page.Unloaded += (_, _) => timer.Stop();
        View = page;
    }

    /// <summary>An item's fields as its page shows them, from the login's to its tags: the item's own or an earlier version's.</summary>
    void Fields(ItemData data, StackPanel col)
    {
        var main = Group();
        if (data.Username.Length > 0) main.Children.Add(FieldRow(L("Username"), data.Username, secret: false, mono: false));
        if (data.Password.Length > 0) main.Children.Add(FieldRow(L("Password"), data.Password, secret: true, mono: true));
        if (data.Totp.Length > 0) main.Children.Add(TotpRow(data.Totp, L("One-time code")));
        foreach (var u in data.Urls) main.Children.Add(UrlRow(u, L("Website")));
        if (main.Children.Count > 0) col.Children.Add(Card(main, 4));
        foreach (var s in Ffi.ShownSections(data.Kind, data.Sections))
        {
            var fields = s.Fields.Where(f => f.Value.Length > 0).ToList();
            if (fields.Count == 0) continue;
            if (s.Title.Length > 0) col.Children.Add(Label(Lookup(s.Title)).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var g = Group();
            foreach (var f in fields)
            {
                g.Children.Add(f.Kind switch
                {
                    "otp" => TotpRow(f.Value, f.Label.Length == 0 ? L("One-time code") : Lookup(f.Label)),
                    "url" => UrlRow(f.Value, f.Label.Length == 0 ? L("Website") : Lookup(f.Label)),
                    "location" => LocationRow(f.Value, Text.FieldName(f.Label, "Location")),
                    _ => FieldRow(Text.FieldName(f.Label), Text.FieldValue(f), secret: Ffi.HiddenKind(f.Kind), mono: Ffi.HiddenKind(f.Kind)),
                });
            }
            col.Children.Add(Card(g, 4));
        }
        if (WifiCodeCard(data) is { } wifi) col.Children.Add(wifi);
        if (SshKeys.Rows(model, data, (label, value) => FieldRow(label, value, secret: false, mono: false)) is { } ssh) col.Children.Add(ssh);
        if (data.Notes.Length > 0) col.Children.Add(Card(NotesRow(data.Notes, data.ConcealNotes), 4));
        if (data.Tags.Length > 0)
        {
            var tags = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6 };
            foreach (var t in data.Tags) tags.Children.Add(new Border { Child = Muted("#" + t), Background = P.Surface, CornerRadius = new CornerRadius(6), Padding = new Thickness(8, 4, 8, 4) });
            col.Children.Add(tags);
        }
    }

    /// <summary>
    /// The History section: one row per save, newest first, saying what it changed. The item as it is now isn't opened;
    /// each earlier version opens in the item's place.
    /// </summary>
    void History(ItemData data, StackPanel col)
    {
        if (data.History.Length == 0) return;
        HistoryEntry[] entries;
        try { entries = model.Core.ItemHistory(r.Account, r.Vault, r.Item); }
        catch (PlaintextException) { return; }
        col.Children.Add(Label(L("History")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        var g = Group();
        foreach (var e in entries)
        {
            // Titles, labels, tags and file names come from whoever saved the item: shown as plain text.
            var what = string.Join(", ", e.Changes.Select(Text.Change));
            if (e.Version == null)
            {
                g.Children.Add(Col(0, T(what), Muted(Lf("Now · {date}", ("date", Text.Date(e.Updated))), 12)).Also(c => c.Padding = new Thickness(12, 8, 12, 8)));
                continue;
            }
            var at = e.Updated;
            var row = SharingPage.RowButton(Spread(Col(0, T(what), Muted(Text.Date(e.Updated), 12)), Glyph(Chevron, 12, P.Muted).Also(x => x.VerticalAlignment = VerticalAlignment.Center)),
                $"{what}, {Text.Date(e.Updated)}", () => home.OpenVersion(r, at));
            ToolTipService.SetToolTip(row, L("Open this version"));
            // Back from this version: the keyboard goes to its row.
            if (home.TakeClosedVersion(r, at)) row.Loaded += (_, _) => { row.Focus(FocusState.Programmatic); row.StartBringIntoView(); };
            g.Children.Add(row);
        }
        col.Children.Add(Card(g, 4));
        col.Children.Add(Muted(L("Plaintext keeps the last 10 versions."), 12));
    }

    /// <summary>
    /// An earlier version (<paramref name="index"/> into the item's history) read-only in the item's place, laid out like
    /// the item: concealed fields stay hidden until revealed, and copying works. Back (Escape too) and Restore….
    /// </summary>
    (UIElement, ItemData?) VersionPage(ItemData data, int index, ulong at)
    {
        var back = Icon(BackSymbol, L("Back to the item"), home.CloseVersion);
        back.HorizontalAlignment = HorizontalAlignment.Left;
        ItemData? v = null;
        try { v = model.Core.ItemVersion(r.Account, r.Vault, r.Item, (uint)index); }
        catch (PlaintextException) { }
        Button? restore = null;
        // A version that can't be read isn't offered for restoring.
        if (v != null && model.CanWrite(r.Account, r.Vault) && data.Trashed == 0)
        {
            restore = Primary(L("Restore…"), () => Dialogs.Run(model, async () =>
            {
                if (await Confirm(View!.XamlRoot, Lf("Restore the version from {date}", ("date", Text.Date(at))), L("The item goes back to how it was then. What it is now stays in its history."), L("Restore"), danger: false))
                    model.RestoreVersion(r, at, home.VersionGone);
            }), enabled: !model.Running.Contains("version/" + r.Key));
            restore.HorizontalAlignment = HorizontalAlignment.Right;
        }
        var top = Spread(back, restore);
        // Just opened, the keyboard goes to the pane (the row that opened it is gone); not when a sync draws it again.
        if (home.TakeVersionOpened()) back.Loaded += (_, _) => back.Focus(FocusState.Programmatic);
        var col = Col(12, top);
        if (v == null) col.Children.Add(Muted(L("This version can't be read.")));
        else
        {
            col.Children.Add(Row(14, Icons.Tile(model, v.Title, Ffi.ItemBrand(v.Title, v.Urls, v.Kind, v.Sections), r.Account, Icons.Host(model, r.Account, r.Vault, v.Urls), 56, first: true), Col(2, T(Text.Untitled(v.Title), 22, semibold: true), Muted(Lf("Version from {date}", ("date", Text.Date(at)))))
                .Also(c => c.VerticalAlignment = VerticalAlignment.Center)));
            Fields(v, col);
        }
        col.Children.Add(new Border { Height = 24 });
        var page = Ui.Page(col, 760);
        page.Unloaded += (_, _) => timer.Stop();
        return (page, v);
    }

    /// <summary>The item's passkeys, each with Delete where the item can be edited, and how many an import couldn't read.</summary>
    void PasskeyList(bool canEdit, StackPanel col)
    {
        ItemPasskeys p;
        try { p = model.Core.ItemPasskeys(r.Account, r.Vault, r.Item); }
        catch (PlaintextException) { return; }
        if (p.Passkeys.Length == 0 && p.Unreadable == 0) return;
        col.Children.Add(Label(L("Passkeys")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        if (p.Passkeys.Length > 0)
        {
            var g = Group();
            var removing = model.Running.Contains("passkey/" + r.Key);
            foreach (var k in p.Passkeys)
            {
                var sub = string.Join(" · ", new[] { k.UserName, k.Created > 0 ? Lf("Created {date}", ("date", Text.Date(k.Created))) : "" }.Where(x => x.Length > 0));
                var rm = canEdit ? Icon(Symbol.Delete, Lf("Delete the passkey for {site}", ("site", k.RpId)), () => Dialogs.Run(model, async () =>
                {
                    if (await Confirm(View.XamlRoot, Lf("Delete the passkey for {site}?", ("site", k.RpId)), L("You won't be able to sign in to that site with it on any of your devices. This can't be undone."), L("Delete")))
                        model.RemovePasskey(r, k.CredentialId);
                })).Also(b => b.IsEnabled = !removing) : null;
                var row = Spread(Row(10, Glyph("\uE8D7", 16, P.Muted).Also(x => x.VerticalAlignment = VerticalAlignment.Center), Col(0, T(k.RpId), sub.Length > 0 ? Muted(sub, 12) : null)), rm);
                row.Padding = new Thickness(12, 6, 4, 6);
                g.Children.Add(row);
            }
            col.Children.Add(Card(g, 4));
        }
        if (p.Unreadable > 0) col.Children.Add(Muted(Lf("{n} passkeys couldn't be imported.", ("n", p.Unreadable))));
    }

    static StackPanel Group() => new() { Spacing = 0 };

    /// <summary>The items that belong with this one (UI.md "Item detail"), each opening on a click, and where the item can be changed, taken off, and more added.</summary>
    UIElement Related(ItemSummary[] items, bool canEdit)
    {
        var g = Group();
        foreach (var s in items)
        {
            g.Children.Add(Spread(Opens(s, ItemNote(s)), canEdit ? Icon(Symbol.Remove, Lf("Remove {name} from related items", ("name", Text.Untitled(s.Title))), () => model.SetRelated(r, s.Id, false))
                .Also(b => { b.VerticalAlignment = VerticalAlignment.Center; b.IsEnabled = !model.Running.Contains($"related/{r.Key}/{s.Id}"); }) : null));
        }
        if (canEdit)
        {
            var add = Link(L("Add related item"), () => Dialogs.Run(model, async () =>
            {
                if (await PickRelated(items) is { } other) model.SetRelated(r, other.Id, true);
            }));
            add.HorizontalAlignment = HorizontalAlignment.Left;
            add.Margin = new Thickness(4, 2, 0, 2);
            g.Children.Add(add);
        }
        return Col(4, Label(L("Related items")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)), Card(g, 4));
    }

    static string ItemNote(ItemSummary s) => s.Subtitle.Length > 0 ? s.Subtitle : Text.KindName(s.Kind);

    /// <summary>A row for another item, which opens it.</summary>
    Button Opens(ItemSummary s, string note)
    {
        var row = SharingPage.RowButton(ItemLine(model, s, note), $"{Text.Untitled(s.Title)}, {note}", () => home.Open(HomeScreen.Ref(s)));
        row.Padding = new Thickness(12, 6, 12, 6);
        row.CornerRadius = new CornerRadius(8);
        return row;
    }

    static UIElement ItemLine(Model model, ItemSummary s, string note) => Row(12, Icons.Tile(model, s, 32),
        Col(0, T(Text.Untitled(s.Title), wrap: false), T(note, 12, P.Muted, wrap: false)).Also(c => c.VerticalAlignment = VerticalAlignment.Center));

    /// <summary>Another item of the same vault, to show on this one's page. Null when none was chosen.</summary>
    Task<ItemSummary?> PickRelated(ItemSummary[] related) => PickItem(model, View.XamlRoot, L("Add related item"),
        [Muted(L("Pick an item in the same vault. Each will show the other on its page."))], L("Search"), L("This vault has no other items to add."), ItemNote,
        query => [.. model.Core.Items(r.Account, r.Vault, query, false).Where(s => s.Id != r.Item && related.All(x => x.Id != s.Id))]);

    /// <summary>One of the items <paramref name="found"/> gives for a search, in a dialog under <paramref name="intro"/>; <paramref name="empty"/> says there are none to search. Null when none was chosen.</summary>
    public static async Task<ItemSummary?> PickItem(Model model, XamlRoot root, string title, UIElement[] intro, string hint, string empty, Func<ItemSummary, string> note, Func<string, ItemSummary[]> found)
    {
        var search = new TextBox { PlaceholderText = hint, CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(search, hint);
        var list = new ListView { SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true, MaxHeight = 320, MinWidth = 320 };
        AutomationProperties.SetName(list, L("Items"));
        // Only the rows in sight are made: a vault can hold thousands.
        list.ItemTemplate = (DataTemplate)Microsoft.UI.Xaml.Markup.XamlReader.Load("<DataTemplate xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\"><Border/></DataTemplate>");
        list.ContainerContentChanging += (_, e) =>
        {
            if (e.InRecycleQueue || e.Item is not ItemSummary s || e.ItemContainer.ContentTemplateRoot is not Border row) return;
            row.Child = ItemLine(model, s, note(s));
            AutomationProperties.SetName(e.ItemContainer, $"{Text.Untitled(s.Title)}, {note(s)}");
            e.Handled = true;
        };
        var none = Muted("");
        void Fill()
        {
            var items = found(search.Text);
            list.ItemsSource = items;
            none.Text = search.Text.Length == 0 ? empty : L("No matches");
            none.Visibility = items.Length == 0 && none.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        }
        Fill();
        search.TextChanged += (_, _) => Fill();
        var d = new ContentDialog
        {
            XamlRoot = root,
            Title = title,
            Content = Col(12, [.. intro, search, none, list]),
            CloseButtonText = L("Cancel"),
        }.Localized();
        d.Opened += (_, _) => search.Focus(FocusState.Programmatic); // ready to type, whatever intro begins with
        ItemSummary? chosen = null;
        list.ItemClick += (_, e) => { chosen = e.ClickedItem as ItemSummary; d.Hide(); };
        await d.ShowAsync();
        return chosen;
    }

    /// <summary>Each file with Open, Save and (when it can be edited) Remove; then Add attachment.</summary>
    UIElement Attachments(ItemData data, bool canEdit)
    {
        var g = Group();
        foreach (var file in data.Files)
        {
            // Shown as it's saved: no characters that reorder it (a shared vault's "invoice\u202Efdp.exe").
            var f = file with { Name = Text.FileName(file.Name) };
            var row = Spread(Row(10, Glyph("\uE723", 16, P.Muted).Also(x => x.VerticalAlignment = VerticalAlignment.Center), Col(0, T(f.Name), Muted(Text.Size(f.Size), 12))),
                Icon(Symbol.OpenFile, Lf("Open {name}", ("name", f.Name)), () => { if (Files.Openable(f.Name)) model.OpenFile(r, f, path => Files.Launch(model, path)); else model.Say(Files.NotOpened); }),
                Icon(Symbol.Save, Lf("Save {name}", ("name", f.Name)), () => Dialogs.Run(model, async () => { if (await Files.Save(model, Text.FileName(f.Name)) is string path) model.SaveFile(r, f, path); })),
                canEdit ? Icon(Symbol.Delete, Lf("Remove {name}", ("name", f.Name)), () => Dialogs.Run(model, async () =>
                {
                    if (await Confirm(View.XamlRoot, Lf("Remove {name}?", ("name", f.Name)), L("It's taken off this item on all your devices."), L("Remove"))) model.RemoveFile(r, f);
                })) : null);
            row.Padding = new Thickness(12, 6, 4, 6);
            g.Children.Add(row);
        }
        if (canEdit)
        {
            var add = Link(L("Add attachment"), () => Dialogs.Run(model, async () => { if (await Files.Open(model) is string path) model.Attach(r, path); }));
            add.HorizontalAlignment = HorizontalAlignment.Left;
            add.Margin = new Thickness(4, 2, 0, 2);
            g.Children.Add(add);
        }
        return Col(4, Label(L("Attachments")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)), Card(g, 4));
    }

    /// <summary>Label above value. Clicking copies; secrets show dots with reveal and large-type buttons.</summary>
    UIElement FieldRow(string label, string value, bool secret, bool mono, bool large = true)
    {
        var shown = !secret;
        var text = T(secret ? "••••••••••••" : value, 15, mono: mono);
        // A secret isn't selectable: a Ctrl+C of a selection would skip the copy that keeps it out of clipboard history.
        text.IsTextSelectionEnabled = !secret;
        var trailing = new List<UIElement?>();
        if (secret)
        {
            Button eye = null!;
            eye = Icon(Symbol.View, Lf("Reveal {label}", ("label", label)), () =>
            {
                shown = !shown;
                text.Text = shown ? value : "••••••••••••";
                AutomationProperties.SetName(eye, shown ? Lf("Hide {label}", ("label", label)) : Lf("Reveal {label}", ("label", label)));
                ToolTipService.SetToolTip(eye, shown ? Lf("Hide {label}", ("label", label)) : Lf("Reveal {label}", ("label", label)));
            });
            trailing.Add(eye);
            if (large) trailing.Add(Icon(Symbol.FontSize, Lf("Show {label} in large type", ("label", label)), () => _ = LargeType(value)));
        }
        trailing.Add(Icon(Symbol.Copy, Lf("Copy {label}", ("label", label)), () => model.CopyValue(value, label, sensitive: secret), P.Accent));
        var row = Spread(Col(2, Label(label), text).Also(c => c.VerticalAlignment = VerticalAlignment.Center), [.. trailing]);
        return Clickable(row, () => model.Copy(value, label, sensitive: secret));
    }

    /// <summary>The notes with a button that copies them as typed; hidden ones are dots until revealed, and never
    /// selectable (see <see cref="FieldRow"/>).</summary>
    Grid NotesRow(string notes, bool secret)
    {
        var label = L("Notes");
        var body = new Border { Child = secret ? T("••••••••••••", 15) : NotesText(notes, selectable: true) };
        var trailing = new List<UIElement?>();
        if (secret)
        {
            var shown = false;
            Button eye = null!;
            eye = Icon(Symbol.View, Lf("Reveal {label}", ("label", label)), () =>
            {
                shown = !shown;
                body.Child = shown ? NotesText(notes, selectable: false) : T("••••••••••••", 15);
                AutomationProperties.SetName(eye, shown ? Lf("Hide {label}", ("label", label)) : Lf("Reveal {label}", ("label", label)));
                ToolTipService.SetToolTip(eye, shown ? Lf("Hide {label}", ("label", label)) : Lf("Reveal {label}", ("label", label)));
            });
            trailing.Add(eye);
        }
        trailing.Add(Icon(Symbol.Copy, Lf("Copy {label}", ("label", label)), () => model.CopyValue(notes, label, sensitive: secret), P.Accent));
        foreach (var b in trailing) ((FrameworkElement)b!).VerticalAlignment = VerticalAlignment.Top;
        var row = Spread(Col(4, Label(label), body), [.. trailing]);
        row.Padding = new Thickness(12, 8, 4, 12);
        return row;
    }

    /// <summary>Notes with their Markdown shown, as the core reads it (Ffi.NotesBlocks, DESIGN "Notes"): only styled text,
    /// since anyone who can write to the vault wrote them. A link's address is always in the text.</summary>
    static StackPanel NotesText(string notes, bool selectable)
    {
        var col = Col(0);
        var last = NoteKind.Heading;
        foreach (var b in Ffi.NotesBlocks(notes))
        {
            var code = b.Kind == NoteKind.Code;
            var heading = b.Kind == NoteKind.Heading;
            var t = T("", heading ? b.Level == 1 ? 18 : 16 : code ? 13 : 15, semibold: heading, mono: code);
            t.IsTextSelectionEnabled = selectable;
            foreach (var s in b.Spans)
            {
                Microsoft.UI.Xaml.Documents.InlineCollection into = t.Inlines;
                if (s.Link is { } url)
                {
                    var link = new Microsoft.UI.Xaml.Documents.Hyperlink { Foreground = P.Accent };
                    link.Click += (_, _) => _ = OpenNoteLink(url);
                    t.Inlines.Add(link);
                    into = link.Inlines;
                }
                var lines = s.Text.Split('\n');
                for (var i = 0; i < lines.Length; i++)
                {
                    if (i > 0) into.Add(new Microsoft.UI.Xaml.Documents.LineBreak());
                    var run = new Microsoft.UI.Xaml.Documents.Run { Text = lines[i] };
                    if (s.Bold) run.FontWeight = Microsoft.UI.Text.FontWeights.Bold;
                    if (s.Italic) run.FontStyle = Windows.UI.Text.FontStyle.Italic;
                    if (s.Code) run.FontFamily = Mono;
                    into.Add(run);
                }
            }
            FrameworkElement block = t;
            if (code) block = new Border { Child = t, Background = P.Code, CornerRadius = new CornerRadius(8), Padding = new Thickness(10) };
            if (b.Kind == NoteKind.Item)
            {
                var g = new Grid { ColumnSpacing = 8 };
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                g.Children.Add(T(b.Marker, 15, P.Muted));
                Grid.SetColumn(t, 1);
                g.Children.Add(t);
                block = g;
            }
            if (heading) AutomationProperties.SetHeadingLevel(t, Microsoft.UI.Xaml.Automation.Peers.AutomationHeadingLevel.Level3);
            var top = col.Children.Count == 0 ? 0 : heading ? 14 : b.Kind == NoteKind.Item && last == NoteKind.Item ? 2 : 8;
            block.Margin = new Thickness(b.Kind == NoteKind.Item ? 18 * b.Level : 0, top, 0, 0);
            last = b.Kind;
            col.Children.Add(block);
        }
        return col;
    }

    /// <summary>A link in a note, https, http or mailto only (the core gives no other).</summary>
    static async Task OpenNoteLink(string url)
    {
        if (Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme is "https" or "http" or "mailto") await Windows.System.Launcher.LaunchUriAsync(uri);
    }

    /// <summary>A Wi-Fi item's code for a phone's camera (DESIGN "Wi-Fi codes"): it holds the password, so it's drawn only
    /// on a click, as a password shows, and goes with the item's page. Null for any other item.</summary>
    static Border? WifiCodeCard(ItemData data)
    {
        switch (Ffi.WifiCode(data))
        {
            case WifiCode.Enterprise: return Card(Muted(L("Networks that sign each person in (WPA Enterprise) can't be joined with a QR code.")), 12);
            case WifiCode.Code code:
                var shown = Col(12);
                Button b = null!;
                b = Secondary(L("Show QR code"), () =>
                {
                    var show = shown.Children.Count == 0;
                    shown.Children.Clear();
                    if (show)
                    {
                        shown.Children.Add(AccountPage.QrImage(code.Text, 240, L("Wi-Fi QR code")).Also(i => i.HorizontalAlignment = HorizontalAlignment.Left));
                        shown.Children.Add(Muted(L("Scan it with a phone's camera to join the network. Anyone who can see it can join too.")));
                    }
                    b.Content = show ? L("Hide QR code") : L("Show QR code");
                    AutomationProperties.SetName(b, (string)b.Content);
                    shown.Margin = new Thickness(0, show ? 12 : 0, 0, 0);
                });
                b.HorizontalAlignment = HorizontalAlignment.Left;
                return Card(Col(0, b, shown), 12);
            default: return null;
        }
    }

    UIElement UrlRow(string url, string label)
    {
        var row = Spread(Col(2, Label(label), T(url, 15, P.Accent)).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
            Icon(Symbol.Copy, Lf("Copy {label}", ("label", label)), () => model.CopyValue(url, label, sensitive: false)),
            Icon(Symbol.Globe, Lf("Open {name}", ("name", label)), () => _ = OpenUrl(url)));
        return Clickable(row, () => _ = OpenUrl(url));
    }

    /// <summary>A location: its text to copy, and a button that says which map gets it before it goes there. Windows has
    /// no maps app of its own any more, so that's OpenStreetMap in the browser.</summary>
    UIElement LocationRow(string value, string label)
    {
        var row = FieldRow(label, value, secret: false, mono: false);
        if (Ffi.LocationLink(value, "osm") is not { } link) return row;
        return Col(0, row, Secondary(L("Open on OpenStreetMap"), () => _ = OpenUrl(link)).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.Margin = new Thickness(12, 0, 0, 8); }));
    }

    public static async Task OpenUrl(string url)
    {
        var u = url.Contains("://") ? url : "https://" + url;
        if (!u.StartsWith("https://") && !u.StartsWith("http://")) return;
        if (Uri.TryCreate(u, UriKind.Absolute, out var uri)) await Windows.System.Launcher.LaunchUriAsync(uri);
    }

    /// <summary>The current code with a countdown ring; clicking copies; the next code shows in the last five seconds.</summary>
    UIElement TotpRow(string spec, string label)
    {
        if (Ffi.TotpCode(spec) == null) return FieldRow(label, L("That one-time code setup isn't valid."), secret: false, mono: false);
        var code = T("", 22, mono: true);
        var next = Muted("", 12);
        next.FontFamily = Mono;
        var ring = new ProgressRing { IsIndeterminate = false, Width = 32, Height = 32, Maximum = 1 };
        var seconds = Muted("", 11);
        var ringBox = new Grid { Children = { ring, seconds.Also(s => { s.HorizontalAlignment = HorizontalAlignment.Center; s.VerticalAlignment = VerticalAlignment.Center; }) }, VerticalAlignment = VerticalAlignment.Center };
        TotpCode? current = null;
        void Tick()
        {
            current = Ffi.TotpCode(spec);
            if (current == null) return;
            code.Text = Text.Grouped(current.Code);
            next.Text = current.Remaining <= 5 ? Lf("Next: {code}", ("code", Text.Grouped(current.Next))) : "";
            next.Visibility = current.Remaining <= 5 ? Visibility.Visible : Visibility.Collapsed;
            ring.Value = (double)current.Remaining / current.Period;
            ring.Foreground = current.Remaining <= 5 ? P.Warn : P.Accent;
            seconds.Text = current.Remaining.ToString();
            AutomationProperties.SetName(ringBox, Lf("{n} seconds left", ("n", current.Remaining)));
        }
        Tick();
        timer.Tick += (_, _) => Tick();
        timer.Start();
        var row = Spread(Col(2, Label(label), code, next).Also(c => c.VerticalAlignment = VerticalAlignment.Center), ringBox,
            Icon(Symbol.Copy, L("Copy one-time code"), () => { if (current != null) model.CopyValue(current.Code, L("One-time code")); }, P.Accent));
        return Clickable(row, () => { if (current != null) model.Copy(current.Code, L("One-time code")); });
    }

    static UIElement Clickable(Grid row, Action onClick)
    {
        var b = new Border { Child = row, Padding = new Thickness(12, 8, 4, 8), MinHeight = 56, Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent), CornerRadius = new CornerRadius(8) };
        b.Tapped += (_, e) => { if (!OnButton(e.OriginalSource, b)) onClick(); };
        b.PointerEntered += (_, _) => b.Background = P.Code;
        b.PointerExited += (_, _) => b.Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent);
        return b;
    }

    /// <summary>
    /// Watchtower's notes on the item; those that needn't be fixed have Dismiss where the item can be edited, and those
    /// about a shared password and copies name the other items, five at most.
    /// </summary>
    UIElement WatchNotes(WatchItem? w, ulong? breaches, bool canEdit, string title)
    {
        var col = Col(6);
        if (breaches != null) col.Children.Add(Note(Lf("This password appeared in {n} data breaches. Change it.", ("n", breaches.Value))));
        foreach (var f in w?.Findings ?? [])
        {
            var note = Note(f switch
            {
                Finding.Weak => L("This password is easy to guess. Change it."),
                Finding.Reused => Lf("This password is reused in {n} other items. Change it.", ("n", w!.ReusedWith)),
                Finding.Unsecured => L("This website address doesn't use https."),
                Finding.BreachedSite => Lf("{site} had a data breach on {date}, after this password was set. Change it.", ("site", w!.Breach), ("date", Text.Day(w.BreachDay))),
                Finding.Expiring => w!.Expired ? Lf("This expired on {date}. Update it, or archive it if you don’t need it any more.", ("date", Text.Day(w.Expires))) : Lf("This expires on {date}.", ("date", Text.Day(w.Expires))),
                Finding.Duplicate => Lf("This looks like a copy of {n} other items in this vault. Watchtower can merge them.", ("n", w!.Copies)),
                Finding.PasskeyAvailable => L("This site takes passkeys. You can make one in your account’s settings there."),
                _ => L("This site offers two-factor authentication. Add a one-time code."),
            });
            // A group of copies is dismissed as one, on Watchtower's page.
            if (canEdit && f is (Finding.BreachedSite or Finding.Expiring or Finding.NoTwoFactor or Finding.PasskeyAvailable))
            {
                var dismiss = Secondary(L("Dismiss"), () => model.Dismiss(f, r, title, true), enabled: !model.Running.Contains("dismiss/" + r.Key));
                dismiss.MinHeight = 32;
                dismiss.VerticalAlignment = VerticalAlignment.Center;
                ToolTipService.SetToolTip(dismiss, f == Finding.NoTwoFactor ? L("Stop suggesting two-factor for this item, on every device") : L("Dismiss this for this item, on every device"));
                note = Spread(note, dismiss);
            }
            col.Children.Add(note);
            var group = (f switch { Finding.Reused => model.Reused.Select(g => g.Items), Finding.Duplicate => model.Duplicates.Select(g => g.Items), _ => null })?
                .FirstOrDefault(g => g.Any(s => HomeScreen.Ref(s) == r));
            if (group == null) continue;
            var others = Group();
            foreach (var s in group.Where(s => HomeScreen.Ref(s) != r).Take(5)) others.Children.Add(Opens(s, home.WithVault(s) is { Length: > 0 } x ? x : Text.KindName(s.Kind)));
            others.Children.Add(Link(L("Show in Watchtower"), () => home.ShowWatchtower(f)).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left));
            col.Children.Add(others);
        }
        return Card(col, 12);
    }

    /// <summary>One character per box; digits and symbols tinted differently.</summary>
    async Task LargeType(string value)
    {
        var wrap = new VariableSizedWrapGrid { Orientation = Orientation.Horizontal, ItemWidth = 46, ItemHeight = 64, MaximumRowsOrColumns = 12 };
        for (var i = 0; i < value.Length; i++)
        {
            var ch = value[i];
            var color = char.IsDigit(ch) ? P.Accent : !char.IsLetter(ch) ? P.Warn : P.Fg;
            wrap.Children.Add(new Border
            {
                Background = i % 2 == 0 ? P.Surface : P.Code,
                CornerRadius = new CornerRadius(6),
                Margin = new Thickness(2),
                Child = Col(0, T(ch.ToString(), 28, color, semibold: true, mono: true).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center),
                    Muted((i + 1).ToString(), 10).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center)),
            });
        }
        await new ContentDialog { XamlRoot = View.XamlRoot, Content = new ScrollViewer { Content = wrap }, CloseButtonText = L("Done") }.Localized().ShowAsync();
    }
}
