using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// One item: title with monogram, vault and kind, its fields as rows (label above value; secrets as dots with reveal,
/// large type and copy), the one-time code with its countdown, Watchtower's notes, password history, earlier versions.
/// </summary>
sealed class ItemDetail
{
    public readonly UIElement View;
    readonly Model model;
    readonly HomeScreen home;
    readonly ItemRef r;
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromSeconds(1) };

    public ItemDetail(Model model, HomeScreen home, ItemRef r)
    {
        this.model = model;
        this.home = home;
        this.r = r;
        var data = model.Item(r);
        if (data == null)
        {
            View = new Grid { Children = { Muted("This item is no longer here.").Also(t => { t.HorizontalAlignment = HorizontalAlignment.Center; t.VerticalAlignment = VerticalAlignment.Center; }) } };
            return;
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
                actions.Children.Add(Secondary("Restore", () => model.Restore(r)).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
                actions.Children.Add(Secondary("Delete for good", () => { if (model.Summary(r) is { } s) _ = home.DeleteForGood(s, r); }).Also(b => { b.Foreground = P.Danger; b.HorizontalAlignment = HorizontalAlignment.Left; }));
            }
        }
        else
        {
            actions.Children.Add(Icon(data.Favorite ? Symbol.SolidStar : Symbol.OutlineStar, data.Favorite ? "Remove from Favorites" : "Add to Favorites",
                () => model.SetFlags(r, !data.Favorite, data.Archived), data.Favorite ? new Microsoft.UI.Xaml.Media.SolidColorBrush(Windows.UI.Color.FromArgb(255, 0xE0, 0xA8, 0)) : null).Also(b => b.IsEnabled = !flagging));
            if (canEdit) actions.Children.Add(Icon(Symbol.Edit, "Edit (Ctrl+E)", () => home.Edit(r)));
            actions.Children.Add(Icon(Symbol.Share, "Share", () => _ = ShareItem.Show(model, View!.XamlRoot, r, title)));
            if (canEdit)
            {
                var more = new MenuFlyout();
                var archive = new MenuFlyoutItem { Text = data.Archived ? "Unarchive" : "Archive", IsEnabled = !flagging, Icon = new FontIcon { Glyph = "\uE7B8" } };
                archive.Click += (_, _) => model.SetFlags(r, data.Favorite, !data.Archived);
                var move = new MenuFlyoutItem { Text = "Move to vault…", Icon = new SymbolIcon(Symbol.MoveToFolder) };
                move.Click += (_, _) => Dialogs.Run(model, () => home.Move(r));
                var delete = new MenuFlyoutItem { Text = "Delete", Foreground = P.Danger, Icon = new FontIcon { Glyph = "\uE74D" } };
                delete.Click += (_, _) => model.Delete(r, data.Title, () => home.Gone(r, null));
                more.Items.Add(archive);
                more.Items.Add(move);
                more.Items.Add(delete);
                var moreButton = Icon(Symbol.More, "More actions", () => { });
                moreButton.Flyout = more;
                actions.Children.Add(moreButton);
            }
        }

        var col = Col(12);
        col.Children.Add(Spread(Row(14, Monogram(data.Title, 56), Col(2,
            T(Text.Untitled(data.Title), 22, semibold: true),
            Muted(string.Join(" · ", new[] { vault?.Name, Text.KindName(data.Kind) }.Where(x => !string.IsNullOrEmpty(x)))))
            .Also(c => c.VerticalAlignment = VerticalAlignment.Center)), actions.Also(a => a.VerticalAlignment = VerticalAlignment.Center)));
        if (trashed) col.Children.Add(Muted($"Deleted {Text.Date(data.Trashed)}. It's deleted for good 30 days after that."));
        var watch = model.Watch.FirstOrDefault(w => w.AccountId == r.Account && w.VaultId == r.Vault && w.Id == r.Item);
        ulong? breaches = model.Breached.TryGetValue(r.Key, out var n) ? n : null;
        if (watch != null || breaches != null) col.Children.Add(WatchNotes(watch, breaches));

        var main = Group();
        if (data.Username.Length > 0) main.Children.Add(FieldRow("Username", data.Username, secret: false, mono: false));
        if (data.Password.Length > 0) main.Children.Add(FieldRow("Password", data.Password, secret: true, mono: true));
        if (data.Totp.Length > 0) main.Children.Add(TotpRow(data.Totp, "One-time code"));
        foreach (var u in data.Urls) main.Children.Add(UrlRow(u, "Website"));
        if (main.Children.Count > 0) col.Children.Add(Card(main, 4));
        foreach (var s in data.Sections)
        {
            var fields = s.Fields.Where(f => f.Value.Length > 0).ToList();
            if (fields.Count == 0) continue;
            if (s.Title.Length > 0) col.Children.Add(Label(s.Title).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var g = Group();
            foreach (var f in fields)
            {
                g.Children.Add(f.Kind switch
                {
                    "otp" => TotpRow(f.Value, f.Label.Length == 0 ? "One-time code" : f.Label),
                    "url" => UrlRow(f.Value, f.Label.Length == 0 ? "Website" : f.Label),
                    _ => FieldRow(f.Label.Length == 0 ? "Field" : f.Label, f.Value, Text.Concealed(f.Kind), Text.Concealed(f.Kind) || f.Kind == "card_number"),
                });
            }
            col.Children.Add(Card(g, 4));
        }
        // Plain text only: links in notes are never clickable (audit finding 2).
        if (data.Notes.Length > 0 && data.ConcealNotes) col.Children.Add(Card(FieldRow("Notes", data.Notes, secret: true, mono: false, large: false), 4));
        else if (data.Notes.Length > 0) col.Children.Add(Card(Col(4, Label("Notes"), T(data.Notes).Also(t => t.IsTextSelectionEnabled = true)), 12));
        if (data.Tags.Length > 0)
        {
            var tags = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6 };
            foreach (var t in data.Tags) tags.Children.Add(new Border { Child = Muted("#" + t), Background = P.Surface, CornerRadius = new CornerRadius(6), Padding = new Thickness(8, 4, 8, 4) });
            col.Children.Add(tags);
        }
        if (data.Files.Length > 0 || canEdit) col.Children.Add(Attachments(data, canEdit));
        if (data.PasswordHistory.Length > 0)
        {
            col.Children.Add(Label("Password history").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var g = Group();
            foreach (var p in data.PasswordHistory) g.Children.Add(FieldRow(Text.Date(p.Changed), p.Password, secret: true, mono: true, large: false));
            col.Children.Add(Card(g, 4));
        }
        if (data.History.Length > 0 && canEdit)
        {
            col.Children.Add(Label("Earlier versions").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var g = Group();
            for (var i = 0; i < data.History.Length; i++)
            {
                var v = data.History[i];
                var index = (uint)i;
                g.Children.Add(Spread(Col(0, T(Text.Untitled(v.Title)), Muted(Text.Date(v.Updated), 12)), Link("Restore", () => model.RestoreVersion(r, index))).Also(x => x.Padding = new Thickness(12, 6, 4, 6)));
            }
            col.Children.Add(Card(g, 4));
        }
        col.Children.Add(Muted($"Created {Text.Date(data.Created)} · Updated {Text.Date(data.Updated)}", 12).Also(t => t.Margin = new Thickness(0, 12, 0, 24)));
        var page = Ui.Page(col, 760);
        page.Unloaded += (_, _) => timer.Stop();
        View = page;
    }

    static StackPanel Group() => new() { Spacing = 0 };

    /// <summary>Each file with Open, Save and (when it can be edited) Remove; then Add attachment.</summary>
    UIElement Attachments(ItemData data, bool canEdit)
    {
        var g = Group();
        foreach (var file in data.Files)
        {
            // Shown as it's saved: no characters that reorder it (a shared vault's "invoice\u202Efdp.exe").
            var f = file with { Name = Text.FileName(file.Name) };
            var row = Spread(Row(10, Glyph("\uE723", 16, P.Muted).Also(x => x.VerticalAlignment = VerticalAlignment.Center), Col(0, T(f.Name), Muted(Text.Size(f.Size), 12))),
                Icon(Symbol.OpenFile, $"Open {f.Name}", () => { if (Files.Openable(f.Name)) model.OpenFile(r, f, path => Files.Launch(model, path)); else model.Say(Files.NotOpened); }),
                Icon(Symbol.Save, $"Save {f.Name}", () => Dialogs.Run(model, async () => { if (await Files.Save(model, Text.FileName(f.Name)) is string path) model.SaveFile(r, f, path); })),
                canEdit ? Icon(Symbol.Delete, $"Remove {f.Name}", () => Dialogs.Run(model, async () =>
                {
                    if (await Confirm(View.XamlRoot, $"Remove {f.Name}?", "It's taken off this item on all your devices.", "Remove")) model.RemoveFile(r, f);
                })) : null);
            row.Padding = new Thickness(12, 6, 4, 6);
            g.Children.Add(row);
        }
        if (canEdit)
        {
            var add = Link("Add attachment", () => Dialogs.Run(model, async () => { if (await Files.Open(model) is string path) model.Attach(r, path); }));
            add.HorizontalAlignment = HorizontalAlignment.Left;
            add.Margin = new Thickness(4, 2, 0, 2);
            g.Children.Add(add);
        }
        return Col(4, Label("Attachments").Also(l => l.Margin = new Thickness(0, 8, 0, 0)), Card(g, 4));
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
            eye = Icon(Symbol.View, $"Reveal {label}", () =>
            {
                shown = !shown;
                text.Text = shown ? value : "••••••••••••";
                AutomationProperties.SetName(eye, shown ? $"Hide {label}" : $"Reveal {label}");
                ToolTipService.SetToolTip(eye, shown ? $"Hide {label}" : $"Reveal {label}");
            });
            trailing.Add(eye);
            if (large) trailing.Add(Icon(Symbol.FontSize, $"Show {label} in large type", () => _ = LargeType(value)));
        }
        trailing.Add(Icon(Symbol.Copy, $"Copy {label}", () => model.Copy(value, label, sensitive: secret), P.Accent));
        var row = Spread(Col(2, Label(label), text).Also(c => c.VerticalAlignment = VerticalAlignment.Center), [.. trailing]);
        return Clickable(row, () => model.Copy(value, label, sensitive: secret));
    }

    UIElement UrlRow(string url, string label)
    {
        var row = Spread(Col(2, Label(label), T(url, 15, P.Accent)).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
            Icon(Symbol.Copy, $"Copy {label}", () => model.Copy(url, label, sensitive: false)),
            Icon(Symbol.Globe, $"Open {label}", () => _ = OpenUrl(url)));
        return Clickable(row, () => _ = OpenUrl(url));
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
        if (Ffi.TotpCode(spec) == null) return FieldRow(label, "That one-time code setup isn't valid.", secret: false, mono: false);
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
            next.Text = current.Remaining <= 5 ? $"Next: {Text.Grouped(current.Next)}" : "";
            next.Visibility = current.Remaining <= 5 ? Visibility.Visible : Visibility.Collapsed;
            ring.Value = (double)current.Remaining / current.Period;
            ring.Foreground = current.Remaining <= 5 ? P.Warn : P.Accent;
            seconds.Text = current.Remaining.ToString();
            AutomationProperties.SetName(ringBox, $"{current.Remaining} seconds left");
        }
        Tick();
        timer.Tick += (_, _) => Tick();
        timer.Start();
        var row = Spread(Col(2, Label(label), code, next).Also(c => c.VerticalAlignment = VerticalAlignment.Center), ringBox,
            Icon(Symbol.Copy, "Copy one-time code", () => { if (current != null) model.Copy(current.Code, "One-time code"); }, P.Accent));
        return Clickable(row, () => { if (current != null) model.Copy(current.Code, "One-time code"); });
    }

    static UIElement Clickable(Grid row, Action onClick)
    {
        var b = new Border { Child = row, Padding = new Thickness(12, 8, 4, 8), MinHeight = 56, Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent), CornerRadius = new CornerRadius(8) };
        b.Tapped += (s, e) => { if (e.OriginalSource is not FrameworkElement { Parent: Button } && e.OriginalSource is not Button) onClick(); };
        b.PointerEntered += (_, _) => b.Background = P.Code;
        b.PointerExited += (_, _) => b.Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent);
        return b;
    }

    UIElement WatchNotes(WatchItem? w, ulong? breaches)
    {
        var col = Col(6);
        if (breaches != null) col.Children.Add(Note($"This password appeared in {Text.Count((long)breaches, "data breach", "data breaches")}. Change it."));
        foreach (var f in w?.Findings ?? [])
        {
            col.Children.Add(Note(f switch
            {
                Finding.Weak => "This password is easy to guess. Change it.",
                Finding.Reused => $"This password is reused in {w!.ReusedWith} other {(w.ReusedWith == 1 ? "item" : "items")}. Change it.",
                Finding.Unsecured => "This website address doesn't use https.",
                _ => "This site offers two-factor authentication. Add a one-time code.",
            }));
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
        await new ContentDialog { XamlRoot = View.XamlRoot, Content = new ScrollViewer { Content = wrap }, CloseButtonText = "Done" }.ShowAsync();
    }
}
