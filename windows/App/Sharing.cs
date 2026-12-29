using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Storage.Pickers;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Vaults and sharing: each account's vaults and Invite someone. A vault opens its people: Add someone, each member's role
/// (changed where it stands by whoever manages the vault), expiry, verified or a Verify button, and Remove, and its
/// activity. The bar over a vault's list opens it too. Verify opens here too.
/// </summary>
sealed class SharingPage
{
    readonly Model model;
    readonly Border host = new();
    /// <summary>The vault shown, or null for the list of vaults.</summary>
    (string Account, string Id)? open;
    MemberInfo[]? members;
    /// <summary>The open vault's page: its top and its members are drawn again as they change; Add someone between them
    /// stays, with what's typed in it.</summary>
    (UIElement Page, Border Head, AddSomeone Add, Border Body)? vaultPage;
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
            + string.Join(",", model.Running.Where(r => r.StartsWith("revoke/") || r.StartsWith("raise/")));
        if (now == shown) return;
        shown = now;
        if (open == null) { host.Child = Vaults(); return; }
        FillVault(open.Value.Account, open.Value.Id);
        if (host.Child != vaultPage!.Value.Page) host.Child = vaultPage.Value.Page;
    }

    void Open((string Account, string Id) v)
    {
        open = v;
        members = null;
        membersError = null;
        audit = [];
        shown = "";
        var add = new AddSomeone(model, v.Account, v.Id, () => { if (open == v) _ = Load(v.Account, v.Id); });
        var (head, body) = (new Border(), new Border());
        vaultPage = (Page(Col(12, head, add.View, body), 680), head, add, body);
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
            // Someone who joined isn't offered any more; someone who left is again.
            if (vaultPage is { } page) _ = page.Add.Offer();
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
        var col = Col(12, Title(L("Vaults and sharing"), 26),
            Muted(L("Share a vault to give people its items. Each person you share with gets the vault's key, sealed to their own, so the server can't read it.")));
        foreach (var a in model.Accounts)
        {
            if (model.Accounts.Length > 1) col.Children.Add(Label(Text.AccountLabel(a.Server, a.Username)).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var list = Col(0);
            foreach (var v in model.Vaults.Where(v => v.AccountId == a.Id))
            {
                var others = v.Members.Where(n => n != a.Username).ToArray();
                var detail = Lf("{n} items", ("n", v.ItemCount)) + " · " + Text.RoleName(v.Role);
                var with = others.Length == 0 ? null : Muted(others.Length > 3 ? Lf("With {names} and {n} more", ("names", string.Join(", ", others.Take(3))), ("n", others.Length - 3)) : Lf("With {names}", ("names", string.Join(", ", others))), 12);
                var row = Spread(Row(12, Glyph(others.Length > 0 ? "" : "", 18, P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center),
                        Col(0, T(Text.VaultName(v), 15), Muted(detail, 12), with)),
                    Glyph("", 12, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center));
                list.Children.Add(RowButton(row, $"{Text.VaultName(v)}, {detail}", () => Open((v.AccountId, v.Id))));
            }
            col.Children.Add(Card(list, 4));
            if (a.Admin || openServers.Contains(a.Id))
                col.Children.Add(Secondary(L("Invite someone"), () => _ = Invite(a), icon: Symbol.AddFriend).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        }
        AutomationProperties.SetName(col, L("Vaults and sharing"));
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
        if (host.XamlRoot == null) { model.Say(L("The invite couldn't be shown. Make another one.")); return; }
        var d = new ContentDialog
        {
            XamlRoot = host.XamlRoot,
            Title = L("Invite someone"),
            Content = new ScrollViewer
            {
                Content = Col(12,
                    Muted(L("An invite works once. It carries your fingerprint, so the person you invite and you are verified to each other. They scan the code with Plaintext as they create their account, or paste it there.")),
                    AccountPage.QrImage(link, 220, L("Invite code")).Also(i => i.HorizontalAlignment = HorizontalAlignment.Center),
                    T(link, 13, mono: true).Also(t => t.IsTextSelectionEnabled = true)),
            },
            PrimaryButtonText = L("Copy invite"),
            CloseButtonText = L("Done"),
            DefaultButton = ContentDialogButton.Primary,
        }.Localized();
        d.PrimaryButtonClick += (_, e) => { e.Cancel = true; model.Copy(link, L("Invite")); };
        try { await d.ShowAsync(); }
        catch (Exception) { model.Say(L("The invite couldn't be shown. Make another one.")); } // another dialog was open
    }

    /// <summary>Whether you can add people to a vault and change their access. Never the Account vault: it holds the account's login.</summary>
    public static bool Shareable(VaultInfo v) => v.Role == Role.Owner && !v.IsAccount;

    void FillVault(string account, string id)
    {
        var v = model.Vault(account, id)!;
        var owner = v.Role == Role.Owner;
        var manages = Shareable(v);
        var (_, head, add, body) = vaultPage!.Value;
        add.View.Visibility = manages ? Visibility.Visible : Visibility.Collapsed;
        // Someone's access changing: the vault's key too when it's lowered or taken away.
        var rekeying = model.Running.Any(r => r.StartsWith($"revoke/{account}/{id}/"));
        var busy = rekeying || model.Running.Any(r => r.StartsWith($"raise/{account}/{id}/"));
        var col = Col(12);
        col.Children.Add(Icon(BackSymbol, L("Vaults and sharing"), Back).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        col.Children.Add(Title(Text.VaultName(v), 26));
        col.Children.Add(Muted(Lf("{n} items", ("n", v.ItemCount)) + " · " + Text.RoleName(v.Role)));
        if (owner && v.IsAccount) col.Children.Add(Muted(L("This vault can’t be shared: it holds the login for your Plaintext account, with its Secret Key.")));
        if (rekeying) col.Children.Add(Working(L("Replacing the vault key…")));
        head.Child = col;

        col = Col(12);
        col.Children.Add(Label(L("Members")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        if (membersError != null) col.Children.Add(ErrorNote(membersError));
        else if (members == null) col.Children.Add(Skeleton($"members/{account}/{id}"));
        else
        {
            var list = Col(0);
            foreach (var m in members)
            {
                var name = Row(6, T(m.Username + (m.IsMe ? " " + L("(you)") : ""), 15, semibold: true),
                    m.Verified && !m.IsMe ? Glyph("", 14, P.Accent).Also(g => { g.VerticalAlignment = VerticalAlignment.Center; AutomationProperties.SetName(g, L("Verified")); }) : null);
                var access = manages && !m.IsMe;
                var says = string.Join(", ", new[] { access ? null : Text.RoleName(m.Role), m.Expires is ulong e ? Lf("until {date}", ("date", Text.Day(e))) : null }.Where(x => x != null));
                var role = says.Length > 0 ? Muted(says, 12) : null;
                var unverified = !m.Verified && !m.IsMe ? T(L("Not verified yet"), 12, P.Warn) : null;
                var actions = Row(4);
                if (!m.IsMe && !m.Verified) actions.Children.Add(Link(L("Verify"), () => ShowVerify(account, m.Username)));
                if (access) actions.Children.Add(RoleBox(account, id, m, Text.VaultName(v), !busy));
                if (!m.IsMe && owner)
                    actions.Children.Add(Link(L("Remove"), () => _ = Remove(account, id, m.Username)).Also(b => { b.Foreground = P.Danger; b.IsEnabled = !busy; }));
                actions.VerticalAlignment = VerticalAlignment.Center;
                list.Children.Add(Spread(Col(2, name, role, unverified), actions).Also(g => g.Padding = new Thickness(12, 8, 4, 8)));
            }
            col.Children.Add(Card(list, 4));
            if (manages && members.Length > 1) col.Children.Add(Muted(L("Lowering someone’s access replaces the vault key, as removing them does."), 12));
        }
        if (owner && audit.Length > 0)
        {
            col.Children.Add(Label(L("Activity")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var list = Col(0);
            foreach (var e in audit.Take(50))
                list.Children.Add(Col(0, T(e.Text), Muted(Text.When(e.Ts), 12)).Also(c => c.Padding = new Thickness(12, 6, 12, 6)));
            col.Children.Add(Card(list, 4));
        }
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, Text.VaultName(v));
        body.Child = col;
    }

    /// <summary>What a member may do, as a choice that changes it.</summary>
    ComboBox RoleBox(string account, string id, MemberInfo m, string vault, bool enabled)
    {
        var box = new ComboBox { ItemsSource = AddSomeone.Roles.Select(r => Text.RoleName(r)).ToList(), SelectedIndex = Array.IndexOf(AddSomeone.Roles, m.Role), IsEnabled = enabled, VerticalAlignment = VerticalAlignment.Center };
        AutomationProperties.SetName(box, Lf("Access for {name}", ("name", m.Username)));
        box.SelectionChanged += (_, _) =>
        {
            if (box.SelectedIndex < 0 || AddSomeone.Roles[box.SelectedIndex] is var role && role == m.Role) return;
            var what = box.SelectedIndex < Array.IndexOf(AddSomeone.Roles, m.Role) ? "revoke" : "raise";
            // Drawn again either way: with the new role, or (refused) the one they have.
            model.Act($"{what}/{account}/{id}/{m.Username}", async () =>
            {
                try
                {
                    // When it ends stays as it was, but an owner's access never does.
                    await model.Call(c => c.ShareVault(account, id, m.Username, role, role == Role.Owner ? null : m.Expires));
                    model.Flash(AddSomeone.NowCan(m.Username, role, vault));
                }
                finally
                {
                    model.Reload();
                    if (open == (account, id)) await Load(account, id);
                }
            });
        };
        return box;
    }

    async Task Remove(string account, string id, string username)
    {
        if (!await Confirm(host.XamlRoot, Lf("Remove {name}?", ("name", username)),
            L("The vault gets a new key, so they can't open anything added from now on. Anything they already saw may still be on their devices."), L("Remove from vault"))) return;
        model.Act($"revoke/{account}/{id}/{username}", async () =>
        {
            try
            {
                await model.Call(c => c.Revoke(account, id, username));
                model.Flash(Lf("Removed {name}", ("name", username)));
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

    /// <summary>Add someone in a dialog of its own, for a vault just made from Account → Team.</summary>
    public static async Task ShareVault(Model model, XamlRoot root, string account, string vault)
    {
        ContentDialog? d = null;
        var add = new AddSomeone(model, account, vault, () => d?.Hide());
        d = new ContentDialog
        {
            XamlRoot = root,
            Title = L("Share vault"),
            Content = new ScrollViewer { Content = add.View, MinWidth = 360, MinHeight = 320 },
            CloseButtonText = L("Cancel"),
        }.Localized();
        d.Closing += (_, e) => { if (add.Busy && !model.Locked) e.Cancel = true; };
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
            CloseButtonText = L("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        }.Localized();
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
/// Adding someone to a vault: names to pick (your team, the people of your other vaults) or an exact username, then their
/// role and an expiry. <paramref name="shared"/> runs once they're in.
/// </summary>
sealed class AddSomeone
{
    /// <summary>The roles, least first, as every choice of one lists them.</summary>
    public static readonly Role[] Roles = [Role.Reader, Role.Writer, Role.Owner];

    readonly Model model;
    readonly string account, vault;
    readonly Action shared;
    readonly TextBox username = new() { PlaceholderText = L("username"), CornerRadius = new CornerRadius(8), MinWidth = 320 };
    readonly StackPanel people = Col(0), who = Col(6), details;
    readonly TextBlock error = SharingPage.ErrorText();
    readonly SharingPage.Picker<Role> role = SharingPage.Choice(L("Role"), Roles, r => Text.RoleName(r));
    readonly SharingPage.Picker<(long Seconds, string Name)> expiry = SharingPage.Choice(L("Expires"), Model.Expiries, e => e.Name);
    readonly Button share;
    UserData[] names = [];
    string? found;

    public UIElement View { get; }
    public bool Busy { get; private set; }

    public AddSomeone(Model model, string account, string vault, Action shared)
    {
        (this.model, this.account, this.vault, this.shared) = (model, account, vault, shared);
        role.Box.SelectedIndex = 1;
        role.Box.SelectionChanged += (_, _) => expiry.Box.Visibility = role.Value == Role.Owner ? Visibility.Collapsed : Visibility.Visible; // managers can't be given an expiry
        share = Primary(L("Share"), () => _ = Share()).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; });
        details = Col(12, who, role.Box, expiry.Box, share).Also(c => c.Visibility = Visibility.Collapsed);
        username.Header = Spread(T(L("Their username")), Link(L("Find"), () => _ = Find(username.Text)).Also(l => l.Padding = new Thickness(4, 0, 4, 0)));
        AutomationProperties.SetName(username, L("Their username"));
        username.TextChanged += (_, _) =>
        {
            if (found != null && Typed == found) return; // picked from the names: already found
            found = null;
            error.Text = "";
            Draw();
        };
        username.KeyDown += (_, e) =>
        {
            if (e.Key != Windows.System.VirtualKey.Enter) return;
            e.Handled = true;
            _ = found == null ? Find(username.Text) : Share();
        };
        View = Col(12, Label(L("Add someone")), username, people, details, error);
        _ = Offer();
    }

    string Typed => username.Text.Trim().ToLowerInvariant();

    /// <summary>What someone may do in a vault from now on, in a toast.</summary>
    public static string NowCan(string name, Role role, string vault) => role switch
    {
        Role.Reader => Lf("{name} can view {vault} now.", ("name", name), ("vault", vault)),
        Role.Writer => Lf("{name} can edit {vault} now.", ("name", name), ("vault", vault)),
        _ => Lf("{name} can manage {vault} now.", ("name", name), ("vault", vault)),
    };

    /// <summary>Reads again whom to offer. Without them (offline, a server that lists nobody), finding by username still works.</summary>
    public async Task Offer()
    {
        try { names = await model.Call(c => c.PeopleToAdd(account, vault)); }
        catch (Exception) { return; }
        Draw();
    }

    /// <summary>The names that fit what's typed, until someone is found; then what they get.</summary>
    void Draw()
    {
        details.Visibility = found != null ? Visibility.Visible : Visibility.Collapsed;
        people.Children.Clear();
        if (found != null) return;
        foreach (var u in names.Where(u => u.Username.Contains(Typed)).Take(5))
        {
            var row = Row(10, Glyph("\uE77B", 16, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center), T(u.Username, 15), u.Verified ? Glyph("\uE8FB", 14, P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center) : null);
            people.Children.Add(SharingPage.RowButton(row, u.Username + (u.Verified ? ", " + Lower(L("Verified")) : ""), () => { username.Text = u.Username; _ = Find(u.Username); }));
        }
    }

    async Task Find(string name)
    {
        var u = name.Trim().ToLowerInvariant();
        if (u.Length == 0 || Busy) return;
        error.Text = "";
        try
        {
            await model.Call(c => c.Fingerprint(account, u)); // pins their key on first sight
            var verified = await model.Call(c => c.IsVerified(account, u));
            if (Typed != u) return; // the field changed meanwhile: this answer is about someone else
            found = u;
            who.Children.Clear();
            who.Children.Add(Row(6, T(u, 15, semibold: true), verified ? Glyph("\uE8FB", 14, P.Accent).Also(g => AutomationProperties.SetName(g, L("Verified"))) : T(L("Not verified yet"), 12, P.Warn).Also(t => t.VerticalAlignment = VerticalAlignment.Center)));
            Draw();
        }
        catch (Exception e) { if (Typed == u) error.Text = Text.Error(e); }
    }

    async Task Share()
    {
        if (found is not { } person || Busy) return;
        // Read here: the controls belong to this thread, the call runs on another.
        var r = role.Value;
        var until = r == Role.Owner ? null : Model.ExpiresAt(expiry.Value.Seconds);
        Busy = true;
        error.Text = "";
        username.IsEnabled = false;
        Ui.Busy(share, L("Sharing"), DateTime.UtcNow);
        try
        {
            await model.Call(c => c.ShareVault(account, vault, person, r, until));
            Busy = false;
            username.Text = "";
            model.Reload();
            model.Flash(NowCan(person, r, model.Vault(account, vault) is { } v ? Text.VaultName(v) : L("Vault")));
            shared();
        }
        catch (Exception e) { error.Text = Text.Error(e); }
        finally
        {
            Busy = false;
            username.IsEnabled = true;
            Unbusy(share);
        }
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
        scan = new QrInput(model, Lf("That isn't {name}'s Plaintext code.", ("name", username)), Scanned);
        match = Secondary(L("The numbers match"), () => model.Act(Key, async () =>
        {
            await model.Call(c => c.MarkVerified(account, username));
            Verified(username);
        }), icon: Symbol.Accept).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.Visibility = Visibility.Collapsed; });
        view = Page(Col(12,
            Icon(BackSymbol, L("Back"), Close).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left),
            Title(Lf("Verify {name}", ("name", username)), 26),
            Muted(L("This makes sure your server can’t swap their key for its own. Compare the numbers in person or on a call, or scan each other’s code.")),
            theirsSlot,
            Label(L("Your fingerprint")),
            Card(T(model.Account(account)?.Fingerprint ?? "", 18, mono: true).Also(t => t.IsTextSelectionEnabled = true), 14),
            match,
            codeSlot,
            Label(L("Their code")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)),
            Muted(Lf("Ask {name} to open Verify on their device, then scan the code it shows.", ("name", username))),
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
            theirsSlot.Child = Col(12, Label(Lf("{name}’s fingerprint", ("name", username))), Card(T(theirs, 22, mono: true).Also(t => t.IsTextSelectionEnabled = true), 14));
        if (code != null && codeSlot.Child == null)
            codeSlot.Child = Col(12, Label(L("Your code")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)),
                AccountPage.QrImage(code, 200, L("Your verification code")).Also(i => i.HorizontalAlignment = HorizontalAlignment.Left),
                Muted(Lf("Let {name} scan this with Plaintext's Verify.", ("name", username))));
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
            if (who != username) { model.Reload(); model.Flash(Lf("{name} is verified", ("name", who))); return true; }
            Verified(who);
            return true;
        }
        catch (Exception e) { scan.Error(Text.Error(e)); return false; }
    }

    void Verified(string who)
    {
        model.Flash(Lf("{name} is verified", ("name", who)));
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
/// by default; <c>ours</c> and <c>placeholder</c> make it another kind (a new device's sign-in code, say). Without
/// <c>placeholder</c> it has no paste field (the editor's one-time code, whose own field takes a paste).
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

    public QrInput(Model model, string notOurs, Func<string, Task<bool>> use, Func<string, bool>? ours = null, string? placeholder = "plaintext:verify:…", string? paste = null)
    {
        this.model = model;
        this.notOurs = notOurs;
        this.use = use;
        this.ours = ours ?? (c => c.StartsWith("plaintext:verify:"));
        cam = Secondary(L("Use the camera"), () => _ = Camera(), icon: Symbol.Camera);
        var screen = Secondary(L("Scan the screen"), () => _ = Try(() => Scan.FromScreen(MainWindow.Instance.Hwnd),
            L("There's no QR code on the screen. Open the code on this screen, then try again."),
            L("Plaintext couldn't look at the screen. Choose an image of the code instead.")), icon: Symbol.FullScreen);
        var image = Secondary(L("Choose an image"), () => _ = Try(async () =>
        {
            var picker = new FileOpenPicker { SuggestedStartLocation = PickerLocationId.PicturesLibrary, ViewMode = PickerViewMode.Thumbnail };
            foreach (var t in new[] { ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".tif", ".tiff", ".heic", ".webp" }) picker.FileTypeFilter.Add(t);
            WinRT.Interop.InitializeWithWindow.Initialize(picker, MainWindow.Instance.Hwnd);
            model.External = true;
            Windows.Storage.StorageFile? file;
            try { file = await picker.PickSingleFileAsync(); }
            finally { Files.Returned(model); }
            return file == null ? "" : await Scan.FromFile(file);
        }, L("There's no QR code in that image."), L("Plaintext can't read that image. Choose a PNG or JPEG of the code.")), icon: Symbol.Pictures);
        foreach (var b in new[] { cam, screen, image }) b.HorizontalAlignment = HorizontalAlignment.Left;
        view = Col(10, preview, Wrap(8, cam, screen, image));
        if (placeholder != null)
        {
            Button go = null!;
            var field = Field(paste ?? L("Or paste their code"), "", v => { pasted = v; go.IsEnabled = v.Trim().Length > 0; }, placeholder, mono: true);
            OnEnter(field, () => _ = Take(pasted));
            go = Secondary(L("Use this code"), () => _ = Take(pasted), false);
            go.HorizontalAlignment = HorizontalAlignment.Left;
            view.Children.Add(field);
            view.Children.Add(go);
        }
        view.Children.Add(error);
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
        cam.Content = L("Turn the camera off");
        AutomationProperties.SetName(cam, L("Turn the camera off"));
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
        cam.Content = Row(8, new SymbolIcon(Symbol.Camera), new TextBlock { Text = L("Use the camera") });
        AutomationProperties.SetName(cam, L("Use the camera"));
        await c.Stop();
    }
}

/// <summary>Share an item: send it to a person (sealed to their key, to their Inbox) or make a link.</summary>
static class ShareItem
{
    public static async Task Show(Model model, XamlRoot root, ItemRef r, string title)
    {
        var error = SharingPage.ErrorText();
        var mode = new RadioButtons { MaxColumns = 2, Items = { L("Send to a person"), L("Create a link") }, SelectedIndex = 0 };
        AutomationProperties.SetName(mode, L("How to share"));
        var to = new TextBox { CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(to, L("Their username"));
        var expiry = SharingPage.Choice(L("Expires"), Model.Expiries, e => e.Name);
        // Who Find found: Send goes only to them, as a typo can be someone else.
        string? found = null;
        var sending = false; // a Find answering or a mode switch meanwhile doesn't turn Send or Create back on under it
        string? finding = null; // the name the latest lookup is for: not looked up twice at once
        var mine = false; // go on to the account's share links: one dialog at a time
        ContentDialog d = null!;
        var who = Col(6);
        var person = Col(12, Muted(L("It lands in their Inbox, encrypted to their key. Attachments stay in your vault.")), to, who, expiry.Box);
        var linkExpiry = SharingPage.Choice(L("Expires"), Model.LinkExpiries, e => e.Name);
        linkExpiry.Box.SelectedIndex = 1;
        var oneView = new ToggleSwitch { Header = L("Only one view"), OnContent = L("On"), OffContent = L("Off") };
        // What the link shows: all of it unless the person leaves something out.
        var parts = (await model.Call(c => c.ShareParts(r.Account, r.Vault, r.Item)))
            .Select(p => (p.Id, Box: new CheckBox { Content = p.Label.Length == 0 ? L("Field") : Lookup(p.Label), IsChecked = true })).ToList();
        var what = Col(0, [Muted(L("What the link shows")), .. parts.Select(p => p.Box)]).Also(c => c.Visibility = parts.Count > 0 ? Visibility.Visible : Visibility.Collapsed);
        bool Picked() => parts.Count == 0 || parts.Any(p => p.Box.IsChecked == true);
        var link = Col(12, Muted(L("Anyone with this link can see this item until it expires. The key is in the link itself, so the server can't read it.")), linkExpiry.Box, oneView, what,
                Link(L("Your share links"), () => { if (sending) return; mine = true; d.Hide(); }).Also(l => { l.HorizontalAlignment = HorizontalAlignment.Left; l.Padding = new Thickness(0, 4, 0, 4); }))
            .Also(c => c.Visibility = Visibility.Collapsed);
        var made = Col(12).Also(c => c.Visibility = Visibility.Collapsed);
        string? url = null;
        d = SharingPage.Sheet(root, Lf("Share {title}", ("title", Text.Untitled(title))), Col(14, mode, person, link, made, error), L("Send"), error, async () =>
        {
            if (url != null) { model.Copy(url, L("Link")); return false; } // Copy link: the dialog stays
            if (mode.SelectedIndex == 0)
            {
                // Read here: the controls belong to this thread, the calls run on another.
                var (u, until) = (found, Model.ExpiresAt(expiry.Value.Seconds));
                if (u == null) return false;
                sending = true;
                try { await model.Call(c => c.SendItem(r.Account, r.Vault, r.Item, u, until)); } // sealed to the key Find pinned
                finally { sending = false; }
                model.Flash(Lf("Sent to {name}", ("name", u)));
                return true;
            }
            var ids = parts.Where(p => p.Box.IsChecked == true).Select(p => p.Id).ToArray();
            var (page, seconds, once) = (model.Store.LinkPage, (ulong)linkExpiry.Value.Seconds, oneView.IsOn);
            sending = true;
            try { url = await model.Call(c => c.CreateLink(r.Account, r.Vault, r.Item, ids, page, seconds, once)); }
            finally { sending = false; }
            mode.Visibility = link.Visibility = person.Visibility = Visibility.Collapsed; // (switched to a person meanwhile)
            made.Children.Add(Muted(L("Anyone with this link can see this item until it expires.")));
            made.Children.Add(Card(T(url, 13, mono: true).Also(t => t.IsTextSelectionEnabled = true), 12));
            made.Visibility = Visibility.Visible;
            d.PrimaryButtonText = L("Copy link");
            d.CloseButtonText = L("Done");
            return false;
        }, () => url != null || (mode.SelectedIndex == 1 ? Picked() : found != null));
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
                who.Children.Add(Row(6, T(u, 15, semibold: true), verified ? Glyph("", 14, P.Accent).Also(g => AutomationProperties.SetName(g, L("Verified"))) : T(L("Not verified yet"), 12, P.Warn).Also(t => t.VerticalAlignment = VerticalAlignment.Center)));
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
            d.PrimaryButtonText = mode.SelectedIndex == 0 ? L("Send") : L("Create a link");
            d.IsPrimaryButtonEnabled = !sending && (mode.SelectedIndex == 1 ? Picked() : found != null);
        }
        mode.SelectionChanged += (_, _) => Update();
        foreach (var (_, box) in parts) { box.Checked += (_, _) => Update(); box.Unchecked += (_, _) => Update(); }
        to.TextChanged += (_, _) =>
        {
            if (found != null && to.Text.Trim().ToLowerInvariant() == found) return;
            found = null;
            Update();
        };
        // Enter finds; once found, it's the dialog's Send.
        to.KeyDown += (_, e) => { if (e.Key == Windows.System.VirtualKey.Enter && found == null) { e.Handled = true; _ = Find(to.Text); } };
        to.Header = Spread(T(L("Their username")), Link(L("Find"), () => _ = Find(to.Text)).Also(l => l.Padding = new Thickness(4, 0, 4, 0)));
        Update();
        await d.ShowAsync();
        if (mine && !model.Locked) await ShareLinks.Show(model, root, r.Account);
    }
}

/// <summary>The account's own share links that still open (UI.md "Share links"): what each shows, and Delete link.</summary>
static class ShareLinks
{
    public static async Task Show(Model model, XamlRoot root, string account)
    {
        var error = SharingPage.ErrorText();
        var list = Col(12);
        var (deleting, open) = (false, true);
        async Task Load()
        {
            error.Text = "";
            list.Children.Clear();
            list.Children.Add(Skeleton("links/" + account));
            SharedLink[]? links = null;
            try { links = [.. await model.Call(c => c.Links(account))]; }
            catch (Exception e) { error.Text = Text.Error(e); }
            list.Children.Clear();
            if (links == null) list.Children.Add(Secondary(L("Try again"), () => _ = Load()).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            else Draw([.. links]);
        }
        void Draw(List<SharedLink> links)
        {
            list.Children.Clear();
            if (links.Count == 0)
            {
                list.Children.Add(Muted(L("No share links are open right now. To make one, open an item and choose Share.")));
                return;
            }
            list.Children.Add(Muted(L("Anyone who has one of these links can open it. Delete a link, and it stops opening.")));
            var deletes = new List<Button>();
            foreach (var l in links)
            {
                var (title, shows, until) = Model.LinkText(l);
                var delete = new Button { Content = T(L("Delete link"), 14, P.Danger), MinHeight = 40, CornerRadius = new CornerRadius(8) };
                AutomationProperties.SetName(delete, $"{L("Delete link")}, {title}");
                deletes.Add(delete);
                // Asked in a flyout: only one dialog can be open.
                var sure = new Flyout();
                sure.Content = Col(12, T(L("Delete this link?"), 15, semibold: true), Muted(L("It stops opening for everyone who has it, for good.")),
                    Secondary(L("Delete link"), () => { sure.Hide(); _ = Delete(); }).Also(b => b.Foreground = P.Danger)).Also(c => { c.MaxWidth = 280; Localize(c); });
                delete.Flyout = sure;
                async Task Delete()
                {
                    // One at a time, as each redraws the list; the busy one still takes keys.
                    if (deleting) return;
                    deleting = true;
                    error.Text = "";
                    foreach (var b in deletes) b.IsEnabled = b == delete;
                    Busy(delete, L("Deleting"), DateTime.UtcNow);
                    try
                    {
                        // Off the list only once the server says it's gone.
                        await model.Call(c => c.DeleteLink(account, l.Id));
                        links.Remove(l);
                        Draw(links);
                    }
                    catch (Exception e)
                    {
                        Unbusy(delete);
                        foreach (var b in deletes) b.IsEnabled = true;
                        // Closed meanwhile: the link still opens, so the banner says so.
                        if (open) error.Text = Text.Error(e); else model.Show(e);
                    }
                    finally { deleting = false; }
                }
                list.Children.Add(Card(Col(4, T(title, 15, semibold: true), Muted(shows), Muted(until),
                    Wrap(8, l.Url is { } url ? Secondary(L("Copy link"), () => model.Copy(url, L("Link")), icon: Symbol.Copy).Also(b => AutomationProperties.SetName(b, $"{L("Copy link")}, {title}")) : null, delete)
                        .Also(w => w.Margin = new Thickness(0, 6, 0, 0))), 12));
            }
        }
        _ = Load();
        await new ContentDialog
        {
            XamlRoot = root,
            Title = L("Share links"),
            Content = new ScrollViewer { Content = Col(12, error, list), MinWidth = 360 },
            CloseButtonText = L("Done"),
            DefaultButton = ContentDialogButton.Close,
        }.Localized().ShowAsync();
        open = false;
    }
}
