using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Storage.Pickers;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Vaults and sharing: each account's vaults and Invite someone. A vault opens its members (role, expiry, verified or a
/// Verify button), Share vault and Remove for the people who manage it, and its activity. Verify opens here too.
/// </summary>
sealed class SharingPage
{
    readonly Model model;
    readonly Border host = new();
    /// <summary>The vault shown, or null for the list of vaults.</summary>
    (string Account, string Id)? open;
    MemberInfo[]? members;
    AuditData[] audit = [];
    string? membersError;
    /// <summary>The Verify page, kept while it's open so a sync redrawing doesn't stop its camera.</summary>
    VerifyPage? verify;
    /// <summary>Accounts whose server lets anyone sign up: everyone there gets Invite someone, not only the admin.</summary>
    readonly HashSet<string> openServers = [];
    bool inviting;
    string shown = "";

    public SharingPage(Model model, (string Account, string Id)? vault = null)
    {
        this.model = model;
        foreach (var a in model.Accounts.Where(a => !a.Admin)) _ = CheckOpen(a);
        if (vault != null) Open(vault.Value);
        else Refresh();
    }

    public UIElement View => host;

    async Task CheckOpen(AccountInfo a)
    {
        try { if ((await model.Call(_ => Ffi.ServerInfo(a.Server))).Open) { openServers.Add(a.Id); Refresh(); } }
        catch (Exception) { } // unreachable now: no Invite someone, as on Android
    }

    /// <summary>Drawn again only when what it shows changed, so a sync doesn't close an open menu.</summary>
    public void Refresh()
    {
        if (verify != null) { verify.Refresh(); return; }
        if (open is var (a, id) && model.Vault(a, id) == null) { open = null; members = null; } // left, or the account locked
        var now = string.Join("|", model.Vaults.Select(v => $"{v.AccountId}/{v.Id}/{v.Name}/{v.Role}/{v.ItemCount}/{string.Join(",", v.Members)}"))
            + $"|{open}|{membersError}|{(members == null ? "-" : string.Join(",", members.Select(m => $"{m.Username}{m.Role}{m.Verified}{m.Expires}")))}|{audit.Length}|{string.Join(",", openServers)}"
            + string.Join(",", model.Running.Where(r => r.StartsWith("revoke/")));
        if (now == shown) return;
        shown = now;
        host.Child = open == null ? Vaults() : VaultView(open.Value.Account, open.Value.Id);
    }

    void Open((string Account, string Id) v)
    {
        open = v;
        members = null;
        membersError = null;
        audit = [];
        shown = "";
        Refresh();
        _ = Load(v.Account, v.Id);
    }

    void Back() { open = null; members = null; shown = ""; Refresh(); }

    async Task Load(string account, string id)
    {
        try
        {
            var m = await model.Call(c => c.Members(account, id));
            var owner = model.Vault(account, id)?.Role == Role.Owner;
            var log = owner ? await model.Call(c => { try { return c.Audit(account, id); } catch (PlaintextException) { return []; } }) : [];
            if (open != (account, id)) return;
            (members, audit, membersError) = (m, log, null);
        }
        catch (Exception e)
        {
            if (open != (account, id)) return;
            membersError = Text.Error(e);
        }
        Refresh();
    }

    UIElement Vaults()
    {
        var col = Col(12, Title("Vaults and sharing", 26),
            Muted("Share a vault to give people its items. Each person you share with gets the vault's key, sealed to their own, so the server can't read it."));
        foreach (var a in model.Accounts)
        {
            if (model.Accounts.Length > 1) col.Children.Add(Label(Text.AccountLabel(a.Server, a.Username)).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var list = Col(0);
            foreach (var v in model.Vaults.Where(v => v.AccountId == a.Id))
            {
                var others = v.Members.Where(n => n != a.Username).ToArray();
                var detail = $"{v.ItemCount} {(v.ItemCount == 1 ? "item" : "items")} · {Text.RoleName(v.Role)}";
                var with = others.Length == 0 ? null : Muted("With " + string.Join(", ", others.Take(3)) + (others.Length > 3 ? $" and {others.Length - 3} more" : ""), 12);
                var row = Spread(Row(12, Glyph(others.Length > 0 ? "" : "", 18, P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center),
                        Col(0, T(v.Name.Length == 0 ? "Untitled vault" : v.Name, 15), Muted(detail, 12), with)),
                    Glyph("", 12, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center));
                list.Children.Add(RowButton(row, $"{Text.VaultName(v)}, {detail}", () => Open((v.AccountId, v.Id))));
            }
            col.Children.Add(Card(list, 4));
            if (a.Admin || openServers.Contains(a.Id))
                col.Children.Add(Secondary("Invite someone", () => _ = Invite(a), icon: Symbol.AddFriend).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        }
        AutomationProperties.SetName(col, "Vaults and sharing");
        return Page(col, 680);
    }

    /// <summary>A full-width row that opens something.</summary>
    public static Button RowButton(UIElement content, string name, Action onClick)
    {
        var b = new Button
        {
            Content = content,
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

    /// <summary>An invite code (it works once), as a link, a QR code and text to copy.</summary>
    async Task Invite(AccountInfo a)
    {
        if (inviting) return;
        inviting = true;
        string link;
        try { link = await model.Call(c => c.Invite(a.Id)); }
        catch (Exception e) { model.Show(e); return; }
        finally { inviting = false; }
        if (model.Locked) return;
        if (host.XamlRoot == null) { model.Say("The invite couldn't be shown. Make another one."); return; }
        var d = new ContentDialog
        {
            XamlRoot = host.XamlRoot,
            Title = "Invite someone",
            Content = new ScrollViewer
            {
                Content = Col(12,
                    Muted("An invite works once. It carries your fingerprint, so the person you invite and you are verified to each other. They scan the code with Plaintext as they create their account, or paste it there."),
                    AccountPage.QrImage(link, 220, "Invite code").Also(i => i.HorizontalAlignment = HorizontalAlignment.Center),
                    T(link, 13, mono: true).Also(t => t.IsTextSelectionEnabled = true)),
            },
            PrimaryButtonText = "Copy invite",
            CloseButtonText = "Done",
            DefaultButton = ContentDialogButton.Primary,
        };
        d.PrimaryButtonClick += (_, e) => { e.Cancel = true; model.Copy(link, "Invite"); };
        try { await d.ShowAsync(); }
        catch (Exception) { model.Say("The invite couldn't be shown. Make another one."); } // another dialog was open
    }

    UIElement VaultView(string account, string id)
    {
        var v = model.Vault(account, id)!;
        var owner = v.Role == Role.Owner;
        var col = Col(12);
        col.Children.Add(Icon(Symbol.Back, "Vaults and sharing", Back).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        col.Children.Add(Title(v.Name.Length == 0 ? "Untitled vault" : v.Name, 26));
        col.Children.Add(Muted($"{v.ItemCount} {(v.ItemCount == 1 ? "item" : "items")} · {Text.RoleName(v.Role)}"));
        if (owner && !v.IsDefault) col.Children.Add(Primary("Share vault", () => _ = ShareVault(model, host.XamlRoot, account, id, () => { if (open == (account, id)) _ = Load(account, id); })).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; }));
        if (owner && v.IsDefault) col.Children.Add(Muted("This vault can't be shared: it was made when you signed up and holds the login for your Plaintext account."));
        if (model.Running.Any(r => r.StartsWith($"revoke/{account}/{id}/")))
            col.Children.Add(Row(8, new ProgressRing { IsActive = true, Width = 16, Height = 16 }, Muted("Replacing the vault key…")));

        col.Children.Add(Label("Members").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        if (membersError != null) col.Children.Add(ErrorNote(membersError));
        else if (members == null) col.Children.Add(new ProgressRing { IsActive = true, Width = 24, Height = 24, HorizontalAlignment = HorizontalAlignment.Left });
        else
        {
            var list = Col(0);
            foreach (var m in members)
            {
                var name = Row(6, T(m.Username + (m.IsMe ? " (you)" : ""), 15, semibold: true),
                    m.Verified && !m.IsMe ? Glyph("", 14, P.Accent).Also(g => { g.VerticalAlignment = VerticalAlignment.Center; AutomationProperties.SetName(g, "Verified"); }) : null);
                var role = Muted(Text.RoleName(m.Role) + (m.Expires is ulong e ? $", until {Text.Day(e)}" : ""), 12);
                var unverified = !m.Verified && !m.IsMe ? T("Not verified yet", 12, P.Warn) : null;
                var actions = Row(4);
                if (!m.IsMe && !m.Verified) actions.Children.Add(Link("Verify", () => ShowVerify(account, m.Username)));
                if (!m.IsMe && owner)
                    actions.Children.Add(Link("Remove", () => _ = Remove(account, id, m.Username)).Also(b => { b.Foreground = P.Danger; b.IsEnabled = !model.Running.Any(r => r.StartsWith($"revoke/{account}/{id}/")); }));
                actions.VerticalAlignment = VerticalAlignment.Center;
                list.Children.Add(Spread(Col(2, name, role, unverified), actions).Also(g => g.Padding = new Thickness(12, 8, 4, 8)));
            }
            col.Children.Add(Card(list, 4));
        }
        if (owner && audit.Length > 0)
        {
            col.Children.Add(Label("Activity").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var list = Col(0);
            foreach (var e in audit.Take(50))
                list.Children.Add(Col(0, T($"{e.Username} {e.Action}"), Muted(Text.When(e.Ts), 12)).Also(c => c.Padding = new Thickness(12, 6, 12, 6)));
            col.Children.Add(Card(list, 4));
        }
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, v.Name);
        return Page(col, 680);
    }

    async Task Remove(string account, string id, string username)
    {
        if (!await Confirm(host.XamlRoot, $"Remove {username}?",
            "The vault gets a new key, so they can't open anything added from now on. Anything they already saw may still be on their devices.", "Remove from vault")) return;
        model.Act($"revoke/{account}/{id}/{username}", async () =>
        {
            try
            {
                await model.Call(c => c.Revoke(account, id, username));
                model.Flash($"Removed {username}");
            }
            finally
            {
                model.Reload();
                if (open == (account, id)) await Load(account, id);
            }
        });
    }

    void ShowVerify(string account, string username)
    {
        verify = new VerifyPage(model, account, username, done: () =>
        {
            verify = null;
            shown = "";
            if (open is var (a, id)) { Refresh(); _ = Load(a, id); } else Refresh();
        });
        host.Child = verify.View;
    }

    /// <summary>
    /// Find a person by exact username (or pick them from everyone on the server), pick a role and an expiry.
    /// <paramref name="shared"/> runs once they're in. Account → Team's Team vault opens it too.
    /// </summary>
    public static async Task ShareVault(Model model, XamlRoot root, string account, string vault, Action? shared = null)
    {
        string? found = null;
        var error = ErrorText();
        var username = new TextBox { Header = "Their username", PlaceholderText = "username", CornerRadius = new CornerRadius(8), MinWidth = 320 };
        var who = Col(6);
        var role = Choice("Role", [Role.Reader, Role.Writer, Role.Owner], r => Text.RoleName(r));
        var expiry = Choice("Expires", Model.Expiries, e => e.Name);
        var details = Col(12, who, role.Box, expiry.Box).Also(c => c.Visibility = Visibility.Collapsed);
        role.Box.SelectionChanged += (_, _) => expiry.Box.Visibility = role.Value == Role.Owner ? Visibility.Collapsed : Visibility.Visible; // managers can't be given an expiry
        // Selecting picks someone (as the keyboard and screen readers do), but moving the focus with the arrows doesn't.
        var people = new ListView { SelectionMode = ListViewSelectionMode.Single, SingleSelectionFollowsFocus = false, MaxHeight = 220 };
        AutomationProperties.SetName(people, "Everyone on this server");
        var peopleBox = Col(4, Label("Everyone on this server"), people).Also(c => c.Visibility = Visibility.Collapsed);
        var d = Sheet(root, "Share vault", Col(12, username, peopleBox, details, error), "Share", error, async () =>
        {
            // Read here: the controls belong to this thread, the call runs on another.
            var (person, r) = (found, role.Value);
            if (person == null) return false;
            var until = r == Role.Owner ? null : Model.ExpiresAt(expiry.Value.Seconds);
            await model.Call(c => c.ShareVault(account, vault, person, r, until));
            model.Reload();
            model.Flash($"Shared with {person}");
            shared?.Invoke();
            return true;
        }, () => found != null);
        async Task Find(string u)
        {
            u = u.Trim().ToLowerInvariant();
            if (u.Length == 0) return;
            error.Text = "";
            try
            {
                await model.Call(c => c.Fingerprint(account, u)); // pins their key on first sight
                var verified = await model.Call(c => c.IsVerified(account, u));
                if (username.Text.Trim().ToLowerInvariant() != u) return; // the field changed meanwhile: this answer is about someone else
                found = u;
                who.Children.Clear();
                who.Children.Add(Row(6, T(u, 15, semibold: true), verified ? Glyph("", 14, P.Accent).Also(g => AutomationProperties.SetName(g, "Verified")) : T("Not verified yet", 12, P.Warn).Also(t => t.VerticalAlignment = VerticalAlignment.Center)));
                details.Visibility = Visibility.Visible;
                peopleBox.Visibility = Visibility.Collapsed;
                d.IsPrimaryButtonEnabled = true;
            }
            catch (Exception e) { if (username.Text.Trim().ToLowerInvariant() == u) error.Text = Text.Error(e); }
        }
        username.TextChanged += (_, _) =>
        {
            if (found != null && username.Text.Trim().ToLowerInvariant() == found) return; // picked from the list: already found
            found = null;
            if (people.SelectedItem is ListViewItem { Tag: string picked } && picked != username.Text.Trim().ToLowerInvariant()) people.SelectedItem = null; // so picking them again works
            details.Visibility = Visibility.Collapsed;
            peopleBox.Visibility = people.Items.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            d.IsPrimaryButtonEnabled = false;
        };
        username.KeyDown += (_, e) => { if (e.Key == Windows.System.VirtualKey.Enter && found == null) { e.Handled = true; _ = Find(username.Text); } };
        username.Header = Spread(T("Their username"), Link("Find", () => _ = Find(username.Text)).Also(l => l.Padding = new Thickness(4, 0, 4, 0)));
        AutomationProperties.SetName(username, "Their username");
        people.SelectionChanged += (_, _) => { if (people.SelectedItem is ListViewItem { Tag: string u }) { username.Text = u; _ = Find(u); } };
        username.Loaded += (_, _) => username.Focus(FocusState.Programmatic);
        _ = LoadPeople();
        async Task LoadPeople()
        {
            UserData[] all;
            try { all = await model.Call(c => c.Users(account)); }
            catch (Exception) { return; } // finding by username still works
            var me = model.Account(account)?.Username;
            foreach (var u in all.Where(u => !u.Disabled && u.Username != me))
            {
                var row = Row(6, T(u.Username), u.Verified ? Glyph("", 14, P.Accent) : null, u.IsAgent ? Muted(u.Owner is { } o ? $"agent of {o}" : "agent", 12) : null);
                var item = new ListViewItem { Content = row, Tag = u.Username };
                AutomationProperties.SetName(item, u.Username + (u.Verified ? ", verified" : "") + (u.IsAgent ? ", agent" : ""));
                people.Items.Add(item);
            }
            if (found == null && people.Items.Count > 0) peopleBox.Visibility = Visibility.Visible;
        }
        await d.ShowAsync();
    }

    // ----- Dialog pieces, shared with the Inbox and Agents -----

    public static TextBlock ErrorText() => new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 }
        .Also(t => AutomationProperties.SetLiveSetting(t, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite));

    /// <summary>
    /// A dialog whose primary button runs <paramref name="run"/>: it closes when that returns true, and stays open with
    /// the error otherwise. Nothing closes it while it runs, except a lock. <paramref name="ready"/> says whether the
    /// primary button can be pressed now; callers set it again as what's typed changes.
    /// </summary>
    public static ContentDialog Sheet(XamlRoot root, string title, UIElement content, string primary, TextBlock error, Func<Task<bool>> run, Func<bool> ready)
    {
        var d = new ContentDialog
        {
            XamlRoot = root,
            Title = title,
            Content = new ScrollViewer { Content = content, MinWidth = 360 },
            PrimaryButtonText = primary,
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
        };
        var busy = false;
        d.IsPrimaryButtonEnabled = ready();
        d.PrimaryButtonClick += async (_, e) =>
        {
            var wait = e.GetDeferral();
            busy = true;
            error.Text = "";
            d.IsPrimaryButtonEnabled = false;
            try { e.Cancel = !await run(); }
            catch (Exception x) { error.Text = Text.Error(x); e.Cancel = true; }
            finally
            {
                busy = false;
                d.IsPrimaryButtonEnabled = ready(); // what was typed meanwhile counts, not what was there at the click
                wait.Complete();
            }
        };
        d.Closing += (_, e) => { if (busy && !MainWindow.Instance.Model.Locked) e.Cancel = true; };
        return d;
    }

    public sealed record Picker<T>(ComboBox Box, T[] Options)
    {
        public T Value => Options[Math.Max(0, Box.SelectedIndex)];
    }

    public static Picker<T> Choice<T>(string header, T[] options, Func<T, string> name)
    {
        var c = new ComboBox { Header = header, ItemsSource = options.Select(name).ToList(), SelectedIndex = options.Length > 0 ? 0 : -1, MinWidth = 220 };
        return new Picker<T>(c, options);
    }
}

/// <summary>
/// Verify a person: both fingerprints in large monospace and this account's code to scan. Scanning their code checks it
/// against the key pinned for them; "The numbers match" is the comparison in person or on a call. Never from a link.
/// </summary>
sealed class VerifyPage
{
    readonly Model model;
    readonly string account, username;
    readonly Action done;
    readonly QrInput scan;
    // Built once, with slots filled as the fingerprint and code arrive: the scanner (and its camera) stays where it is.
    readonly Border theirsSlot = new(), codeSlot = new(), errorSlot = new();
    readonly Button match;
    readonly UIElement view;
    string? theirs, code, error;

    public VerifyPage(Model model, string account, string username, Action done)
    {
        this.model = model;
        this.account = account;
        this.username = username;
        this.done = done;
        scan = new QrInput(model, $"That isn't {username}'s Plaintext code.", Scanned);
        match = Secondary("The numbers match", () => model.Act(Key, async () =>
        {
            await model.Call(c => c.MarkVerified(account, username));
            Verified(username);
        }), icon: Symbol.Accept).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.Visibility = Visibility.Collapsed; });
        view = Page(Col(12,
            Icon(Symbol.Back, "Back", Close).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left),
            Title($"Verify {username}", 26),
            Muted("This makes sure your server can't swap their key for its own. Compare the numbers in person or on a call, or scan each other's code."),
            theirsSlot,
            Label("Your fingerprint"),
            Card(T(model.Account(account)?.Fingerprint ?? "", 18, mono: true).Also(t => t.IsTextSelectionEnabled = true), 14),
            match,
            codeSlot,
            Label("Their code").Also(l => l.Margin = new Thickness(0, 8, 0, 0)),
            Muted($"Ask {username} to open Verify on their device, then scan the code it shows."),
            scan.View,
            errorSlot,
            new Border { Height = 24 }), 680);
        _ = Load();
    }

    public UIElement View => view;

    async Task Load()
    {
        try
        {
            theirs = await model.Call(c => c.Fingerprint(account, username));
            code = await model.Call(c => c.MyVerifyCode(account));
        }
        catch (Exception e) { error = Text.Error(e); }
        Refresh();
    }

    public void Refresh()
    {
        if (model.Account(account) == null) { Close(); return; } // locked or signed out
        if (theirs != null && theirsSlot.Child == null)
            theirsSlot.Child = Col(12, Label($"{username}'s fingerprint"), Card(T(theirs, 22, mono: true).Also(t => t.IsTextSelectionEnabled = true), 14));
        if (code != null && codeSlot.Child == null)
            codeSlot.Child = Col(12, Label("Your code").Also(l => l.Margin = new Thickness(0, 8, 0, 0)),
                AccountPage.QrImage(code, 200, "Your verification code").Also(i => i.HorizontalAlignment = HorizontalAlignment.Left),
                Muted($"Let {username} scan this with Plaintext's Verify."));
        if (error != null && errorSlot.Child == null) errorSlot.Child = ErrorNote(error);
        match.Visibility = theirs != null ? Visibility.Visible : Visibility.Collapsed;
        match.IsEnabled = !model.Running.Contains(Key);
    }

    string Key => $"verify/{account}/{username}";

    async Task<bool> Scanned(string c)
    {
        try
        {
            var who = await model.Call(x => x.VerifyScanned(account, c.Trim()));
            if (who != username) { model.Reload(); model.Flash($"{who} is verified"); return true; }
            Verified(who);
            return true;
        }
        catch (Exception e) { scan.Error(Text.Error(e)); return false; }
    }

    void Verified(string who)
    {
        model.Flash($"{who} is verified");
        model.Reload();
        Close();
    }

    void Close()
    {
        if (closed) return; // a lock and the Back button, say
        closed = true;
        _ = scan.Stop();
        done();
    }

    bool closed;
}

/// <summary>
/// A QR code: from the webcam, the screen, an image, or pasted. <c>use</c> says whether it took it. Someone's verify code
/// by default; <c>ours</c> and <c>placeholder</c> make it another kind (a new device's sign-in code, say).
/// </summary>
sealed class QrInput
{
    readonly Model model;
    readonly string notOurs;
    readonly Func<string, Task<bool>> use;
    readonly Func<string, bool> ours;
    readonly TextBlock error = SharingPage.ErrorText();
    readonly Border preview = new() { CornerRadius = new CornerRadius(12), Background = P.Code, Height = 260, MaxWidth = 420, HorizontalAlignment = HorizontalAlignment.Left, Visibility = Visibility.Collapsed };
    readonly Button cam;
    readonly StackPanel view;
    QrCamera? camera;
    bool scanning, taking;
    /// <summary>The last code refused: the camera doesn't ask about it again with every frame.</summary>
    string? refused;
    string pasted = "";

    public QrInput(Model model, string notOurs, Func<string, Task<bool>> use, Func<string, bool>? ours = null, string placeholder = "plaintext:verify:…", string paste = "Or paste their code")
    {
        this.model = model;
        this.notOurs = notOurs;
        this.use = use;
        this.ours = ours ?? (c => c.StartsWith("plaintext:verify:"));
        cam = Secondary("Use the camera", () => _ = Camera(), icon: Symbol.Camera);
        var screen = Secondary("Scan the screen", () => _ = Try(() => Scan.FromScreen(MainWindow.Instance.Hwnd),
            "There's no QR code on the screen. Open the code on this screen, then try again.",
            "Plaintext couldn't look at the screen. Choose an image of the code instead."), icon: Symbol.FullScreen);
        var image = Secondary("Choose an image", () => _ = Try(async () =>
        {
            var picker = new FileOpenPicker { SuggestedStartLocation = PickerLocationId.PicturesLibrary, ViewMode = PickerViewMode.Thumbnail };
            foreach (var t in new[] { ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".tif", ".tiff", ".heic", ".webp" }) picker.FileTypeFilter.Add(t);
            WinRT.Interop.InitializeWithWindow.Initialize(picker, MainWindow.Instance.Hwnd);
            model.External = true;
            Windows.Storage.StorageFile? file;
            try { file = await picker.PickSingleFileAsync(); }
            finally { Files.Returned(model); }
            return file == null ? "" : await Scan.FromFile(file);
        }, "There's no QR code in that image.", "Plaintext can't read that image. Choose a PNG or JPEG of the code."), icon: Symbol.Pictures);
        Button go = null!;
        var field = Field(paste, "", v => { pasted = v; go.IsEnabled = v.Trim().Length > 0; }, placeholder, mono: true);
        OnEnter(field, () => _ = Take(pasted));
        go = Secondary("Use this code", () => _ = Take(pasted), false);
        foreach (var b in new[] { cam, screen, image, go }) b.HorizontalAlignment = HorizontalAlignment.Left;
        view = Col(10, preview, Row(8, cam, screen, image), field, go, error);
        view.Unloaded += (_, _) => _ = Stop(); // the page left: the camera goes off
    }

    public UIElement View => view;

    public void Error(string text) => error.Text = text;

    async Task<bool> Take(string code)
    {
        // One at a time: the camera reads the same code again with every frame while the first one is checked.
        if (taking || code.Trim().Length == 0) return false;
        if (!ours(code.Trim())) { error.Text = notOurs; return false; }
        error.Text = "";
        taking = true;
        try { if (!await use(code)) { refused = code; return false; } }
        finally { taking = false; }
        await Stop();
        return true;
    }

    async Task Try(Func<Task<string?>> read, string none, string failed)
    {
        if (scanning) return; // one screen capture or picker at a time
        scanning = true;
        error.Text = "";
        string? code;
        try { code = await read(); }
        catch (Exception) { error.Text = failed; return; }
        finally { scanning = false; }
        if (code == null) error.Text = none;
        else if (code.Length > 0) await Take(code); // "": the picker was cancelled
    }

    async Task Camera()
    {
        if (camera != null) { await Stop(); return; }
        cam.IsEnabled = false;
        error.Text = "";
        refused = null; // the camera on again: a code refused before (a network blip, say) is tried again
        QrCamera c;
        try { c = await QrCamera.Start(code => { if (code != refused) _ = Take(code); }); }
        catch (Exception e) { error.Text = Text.Error(e); cam.IsEnabled = true; return; }
        cam.IsEnabled = true;
        // Left meanwhile, or another start won.
        if (!view.IsLoaded || camera != null || MainWindow.Instance.OutOfSight || model.Locked) { await c.Stop(); return; }
        camera = c;
        MainWindow.Instance.Away += Away;
        preview.Child = c.Preview.Detach();
        preview.Visibility = Visibility.Visible;
        cam.Content = "Turn the camera off";
        AutomationProperties.SetName(cam, "Turn the camera off");
    }

    void Away() => _ = Stop();

    public async Task Stop()
    {
        var c = camera;
        camera = null;
        if (c == null) return;
        MainWindow.Instance.Away -= Away;
        preview.Child = null;
        preview.Visibility = Visibility.Collapsed;
        cam.Content = Row(8, new SymbolIcon(Symbol.Camera), new TextBlock { Text = "Use the camera" });
        AutomationProperties.SetName(cam, "Use the camera");
        await c.Stop();
    }
}

/// <summary>Share an item: send it to a person (sealed to their key, to their Inbox) or make a link.</summary>
static class ShareItem
{
    public static async Task Show(Model model, XamlRoot root, ItemRef r, string title)
    {
        var error = SharingPage.ErrorText();
        var mode = new RadioButtons { MaxColumns = 2, Items = { "Send to a person", "Create a link" }, SelectedIndex = 0 };
        AutomationProperties.SetName(mode, "How to share");
        var to = new TextBox { CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(to, "Their username");
        var expiry = SharingPage.Choice("Expires", Model.Expiries, e => e.Name);
        // Who Find found: Send goes only to them, as a typo can be someone else.
        string? found = null;
        var sending = false; // a Find answering or a mode switch meanwhile doesn't turn Send or Create back on under it
        string? finding = null; // the name the latest lookup is for: not looked up twice at once
        var who = Col(6);
        var person = Col(12, Muted("It lands in their Inbox, encrypted to their key. Attachments stay in your vault."), to, who, expiry.Box);
        var linkExpiry = SharingPage.Choice("Expires", Model.LinkExpiries, e => e.Name);
        linkExpiry.Box.SelectedIndex = 1;
        var oneView = new ToggleSwitch { Header = "Only one view" };
        var link = Col(12, Muted("Anyone with this link can see this item until it expires. The key is in the link itself, so the server can't read it."), linkExpiry.Box, oneView)
            .Also(c => c.Visibility = Visibility.Collapsed);
        var made = Col(12).Also(c => c.Visibility = Visibility.Collapsed);
        string? url = null;
        ContentDialog d = null!;
        d = SharingPage.Sheet(root, $"Share {Text.Untitled(title)}", Col(14, mode, person, link, made, error), "Send", error, async () =>
        {
            if (url != null) { model.Copy(url, "Link"); return false; } // Copy link: the dialog stays
            if (mode.SelectedIndex == 0)
            {
                // Read here: the controls belong to this thread, the calls run on another.
                var (u, until) = (found, Model.ExpiresAt(expiry.Value.Seconds));
                if (u == null) return false;
                sending = true;
                try { await model.Call(c => c.SendItem(r.Account, r.Vault, r.Item, u, until)); } // sealed to the key Find pinned
                finally { sending = false; }
                model.Flash($"Sent to {u}");
                return true;
            }
            var (page, seconds, once) = (model.Store.LinkPage, (ulong)linkExpiry.Value.Seconds, oneView.IsOn);
            sending = true;
            try { url = await model.Call(c => c.CreateLink(r.Account, r.Vault, r.Item, page, seconds, once)); }
            finally { sending = false; }
            mode.Visibility = link.Visibility = person.Visibility = Visibility.Collapsed; // (switched to a person meanwhile)
            made.Children.Add(Muted("Anyone with this link can see this item until it expires."));
            made.Children.Add(Card(T(url, 13, mono: true).Also(t => t.IsTextSelectionEnabled = true), 12));
            made.Visibility = Visibility.Visible;
            d.PrimaryButtonText = "Copy link";
            d.CloseButtonText = "Done";
            return false;
        }, () => url != null || mode.SelectedIndex == 1 || found != null);
        async Task Find(string u)
        {
            u = u.Trim().ToLowerInvariant();
            if (u.Length == 0 || finding == u) return;
            error.Text = "";
            finding = u;
            try
            {
                await model.Call(c => c.Fingerprint(r.Account, u)); // pins their key on first sight
                var verified = await model.Call(c => c.IsVerified(r.Account, u));
                if (to.Text.Trim().ToLowerInvariant() != u) return; // the field changed meanwhile: this answer is about someone else
                found = u;
                who.Children.Clear();
                who.Children.Add(Row(6, T(u, 15, semibold: true), verified ? Glyph("", 14, P.Accent).Also(g => AutomationProperties.SetName(g, "Verified")) : T("Not verified yet", 12, P.Warn).Also(t => t.VerticalAlignment = VerticalAlignment.Center)));
                Update();
            }
            catch (Exception e) { if (to.Text.Trim().ToLowerInvariant() == u) error.Text = Text.Error(e); }
            finally { if (finding == u) finding = null; }
        }
        void Update()
        {
            if (url != null) return;
            person.Visibility = mode.SelectedIndex == 0 ? Visibility.Visible : Visibility.Collapsed;
            link.Visibility = mode.SelectedIndex == 1 ? Visibility.Visible : Visibility.Collapsed;
            who.Visibility = found != null ? Visibility.Visible : Visibility.Collapsed;
            d.PrimaryButtonText = mode.SelectedIndex == 0 ? "Send" : "Create a link";
            d.IsPrimaryButtonEnabled = !sending && (mode.SelectedIndex == 1 || found != null);
        }
        mode.SelectionChanged += (_, _) => Update();
        to.TextChanged += (_, _) =>
        {
            if (found != null && to.Text.Trim().ToLowerInvariant() == found) return;
            found = null;
            Update();
        };
        // Enter finds; once found, it's the dialog's Send.
        to.KeyDown += (_, e) => { if (e.Key == Windows.System.VirtualKey.Enter && found == null) { e.Handled = true; _ = Find(to.Text); } };
        to.Header = Spread(T("Their username"), Link("Find", () => _ = Find(to.Text)).Also(l => l.Padding = new Thickness(4, 0, 4, 0)));
        Update();
        await d.ShowAsync();
    }
}
