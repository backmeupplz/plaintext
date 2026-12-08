using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using uniffi.plaintext_ffi;
using Windows.ApplicationModel.DataTransfer;
using Windows.Foundation;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Account → Team (UI.md "Team"), as the web app has it: the owner's members, seats, invites and payment; a member's
/// team and Leave; an invitee's Join and Decline. Nothing on a server without teams. Windows has no app store between
/// us and paying, so paying always shows.
/// </summary>
sealed class TeamSection
{
    const string Leaving = "They keep the team's cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs.";

    readonly Model model;
    readonly string account;
    readonly Action<string> verify;
    readonly Border host = new() { Visibility = Visibility.Collapsed };
    TeamState? state;
    string? error;
    bool busy, removing;

    /// <param name="verify">Opens Verify for a username.</param>
    public TeamSection(Model model, string account, Action<string> verify)
    {
        this.model = model;
        this.account = account;
        this.verify = verify;
    }

    public UIElement View => host;

    XamlRoot Root => host.XamlRoot;

    // Reads can overlap (a reload after an action, the page's own reload): only the latest one draws.
    int loads;

    public async Task Load()
    {
        var n = ++loads;
        TeamState? s = null;
        string? e = null;
        try { s = await model.Call(c => c.Team(account)); }
        catch (Exception x) { e = Text.Error(x); }
        if (n != loads) return;
        (state, error) = (s, e);
        Build();
    }

    void Build()
    {
        var col = Col(8, Label("Team").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        host.Child = col;
        host.Visibility = error != null || state != null ? Visibility.Visible : Visibility.Collapsed;
        if (error != null)
        {
            col.Children.Add(ErrorNote(error));
            col.Children.Add(Secondary("Try again", () => _ = Load()).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            return;
        }
        if (state == null) return;
        foreach (var i in state.Invites)
            col.Children.Add(Card(Col(10, Line($"{i.Owner}'s team ", i.Name, " invites you."), Row(8,
                Primary("Join", () => Dialogs.Run(model, () => Join(i)), !busy).Also(b => { b.MinWidth = 120; AutomationProperties.SetName(b, $"Join {i.Owner}'s team {i.Name}"); }),
                Secondary("Decline", () => Do(c => c.DeclineTeam(account, i.Team), $"Declined {i.Owner}'s team {i.Name}."), !busy).Also(b => { b.MinWidth = 120; AutomationProperties.SetName(b, $"Decline {i.Owner}'s team {i.Name}"); }))), 14));
        var t = state.Team;
        if (t == null)
        {
            if (state.Invites.Length > 0) return;
            col.Children.Add(Muted("Pay for your family or team: one person pays for everyone's plan, and nobody can see anyone else's items."));
            col.Children.Add(Secondary("Make a team", () => Dialogs.Run(model, NewTeam), !busy, Symbol.People).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            return;
        }
        if (!t.IsOwner)
        {
            col.Children.Add(Line($"You're in {t.Owner}'s team ", t.Name, $", {Text.Paid(t)}."));
            // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
            if (Https(t.Manage) is { } m) col.Children.Add(Web($"Manage subscription at {m.Host}", m));
            col.Children.Add(Danger("Leave team", () => Dialogs.Run(model, () => Leave(t))));
            return;
        }
        Owner(col, t);
    }

    void Owner(StackPanel col, TeamInfo t)
    {
        col.Children.Add(Line("", t.Name, $": {Text.Seats(t)}, {Text.Paid(t)}."));
        if (Https(t.Checkout) is { } pay) col.Children.Add(Web($"Pay for {t.Asked} seat{(t.Asked == 1 ? "" : "s")} at {pay.Host}", pay));
        if (t.Until == null) col.Children.Add(Muted("Once it's paid for, invite the people it pays for.", 12));
        if (Https(t.Manage) is { } manage) col.Children.Add(Web($"Manage subscription at {manage.Host}", manage));

        var list = Col(0);
        foreach (var m in t.Members)
        {
            var name = Row(6, T(m.Username, 15, semibold: true),
                m.Verified ? Glyph("\uE8FB", 14, P.Accent).Also(g => { g.VerticalAlignment = VerticalAlignment.Center; AutomationProperties.SetName(g, "Verified"); }) : null);
            var actions = Row(4);
            if (!m.Verified) actions.Children.Add(Link("Verify", () => verify(m.Username)).Also(b => AutomationProperties.SetName(b, $"Verify {m.Username}")));
            if (!m.IsMe)
                actions.Children.Add(Link("Remove", () => Dialogs.Run(model, () => Remove(m.Username))).Also(b =>
                {
                    b.Foreground = P.Danger;
                    b.IsEnabled = !busy;
                    AutomationProperties.SetName(b, $"Remove {m.Username}");
                }));
            actions.VerticalAlignment = VerticalAlignment.Center;
            list.Children.Add(Spread(Col(2, name, Muted(Text.TeamMember(m), 12)), actions).Also(g => g.Padding = new Thickness(12, 8, 4, 8)));
        }
        foreach (var u in t.Invited)
            list.Children.Add(Spread(Col(2, T(u, 15, semibold: true), Muted("Invited", 12)),
                Link("Cancel invite", () => Do(c => c.TeamUninvite(account, u), $"{u} isn't invited any more.")).Also(b =>
                {
                    b.VerticalAlignment = VerticalAlignment.Center;
                    b.IsEnabled = !busy;
                    AutomationProperties.SetName(b, $"Cancel invite for {u}");
                })).Also(g => g.Padding = new Thickness(12, 8, 4, 8)));
        col.Children.Add(Card(list, 4));

        var others = t.Members.Where(m => !m.IsMe).ToArray();
        col.Children.Add(Row(8,
            Secondary("Invite", () => Dialogs.Run(model, Invite), !busy, Symbol.AddFriend),
            Secondary("Team vault", () => Dialogs.Run(model, TeamVault), !busy, Symbol.NewFolder),
            Secondary("Seats", () => Dialogs.Run(model, () => Seats(t)), !busy, Symbol.People)));
        col.Children.Add(Row(8,
            others.Length > 0 ? Secondary("Hand over", () => Dialogs.Run(model, () => HandOver(t, others)), !busy, Symbol.Switch) : null,
            Danger("Delete team", () => Dialogs.Run(model, () => Delete(t)))));
    }

    /// <summary>A sentence with the team's name in it, set off as the web app does.</summary>
    static TextBlock Line(string before, string name, string after)
    {
        var t = T("");
        t.Inlines.Add(new Run { Text = before });
        t.Inlines.Add(new Run { Text = name, FontWeight = FontWeights.SemiBold });
        t.Inlines.Add(new Run { Text = after });
        return t;
    }

    /// <summary>Rust passes on only Stripe's pages on Stripe's own host; this keeps it to https, as Plan does.</summary>
    static Uri? Https(string? url) => url != null && Uri.TryCreate(url, UriKind.Absolute, out var u) && u.Scheme == "https" ? u : null;

    static HyperlinkButton Web(string text, Uri uri) => new() { Content = text, NavigateUri = uri, Padding = new Thickness(0, 4, 0, 4) };

    Button Danger(string text, Action onClick) =>
        Secondary(text, onClick, !busy).Also(b => { b.Content = T(text, 14, P.Danger); b.HorizontalAlignment = HorizontalAlignment.Left; });

    /// <summary>One team call, its error on the banner, then the team again.</summary>
    async void Do(Action<PlaintextApp> call, string done)
    {
        if (busy) return;
        busy = true;
        Build();
        try
        {
            await model.Call(call);
            model.Reload(); // joining brings the team's plan
            model.Flash(done);
        }
        catch (Exception e) { model.Show(e); }
        finally
        {
            busy = false;
            await Load();
        }
    }

    async Task Join(TeamInviteInfo i)
    {
        if (await Confirm(Root, $"Join {i.Owner}'s team {i.Name}?", "It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it.", "Join", danger: false))
            Do(c => c.JoinTeam(account, i.Team), $"You're in {i.Owner}'s team {i.Name} now.");
    }

    async Task Leave(TeamInfo t)
    {
        var paying = t.Bought ? " Your subscription for it is cancelled, so it runs out unless its owner subscribes." : "";
        if (await Confirm(Root, $"Leave {t.Owner}'s team {t.Name}?", $"It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.{paying}", "Leave team"))
            Do(c => c.LeaveTeam(account), $"You've left {t.Name}.");
    }

    async Task Delete(TeamInfo t)
    {
        if (await Confirm(Root, $"Delete {t.Name}?", "Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change.", "Delete team"))
            Do(c => c.DeleteTeam(account), $"{t.Name} is deleted.");
    }

    /// <summary>How many people, from <paramref name="min"/> to 100 000; null while it's something else.</summary>
    static uint? People(TextBox b, uint min) => uint.TryParse(b.Text.Trim(), out var n) && n >= min && n <= 100_000 ? n : null;

    static TextBox PeopleBox(uint value) => new()
    {
        Header = "People",
        Text = value.ToString(System.Globalization.CultureInfo.InvariantCulture),
        InputScope = new Microsoft.UI.Xaml.Input.InputScope { Names = { new Microsoft.UI.Xaml.Input.InputScopeName(Microsoft.UI.Xaml.Input.InputScopeNameValue.Number) } },
        CornerRadius = new CornerRadius(8),
        HorizontalAlignment = HorizontalAlignment.Left,
        MinWidth = 160,
    };

    /// <summary>A dialog asking for something, which then runs <paramref name="run"/>; the team again once it's done.</summary>
    async Task Ask(string title, UIElement body, string go, TextBlock error, Func<Task> run, Func<bool> ready, params TextBox[] inputs)
    {
        var d = SharingPage.Sheet(Root, title, Col(12, body, error), go, error, async () => { await run(); return true; }, ready);
        foreach (var t in inputs) t.TextChanged += (_, _) => d.IsPrimaryButtonEnabled = ready();
        if (inputs.Length > 0) inputs[0].Loaded += (_, _) => inputs[0].Focus(FocusState.Programmatic);
        if (await d.ShowAsync() == ContentDialogResult.Primary) await Load();
    }

    /// <summary>Make a team: its name and how many people it pays for, the owner included.</summary>
    Task NewTeam()
    {
        var name = new TextBox { Header = "Name", MaxLength = 64, CornerRadius = new CornerRadius(8), MinWidth = 320 };
        var seats = PeopleBox(2);
        return Ask("Make a team", Col(12,
                Muted("For your family or team. You pay for everyone's plan, and nobody can see anyone else's items."),
                name, seats, Muted("You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year.", 12)),
            "Make team", SharingPage.ErrorText(), async () =>
            {
                // Read here: the controls belong to this thread, the call runs on another.
                var (n, s) = (name.Text.Trim(), People(seats, 1)!.Value);
                await model.Call(c => c.CreateTeam(account, n, s));
            }, () => name.Text.Trim().Length > 0 && People(seats, 1) != null, name, seats);
    }

    /// <summary>Invite someone by username, or make an invite link that brings whoever signs up with it in.</summary>
    Task Invite()
    {
        var error = SharingPage.ErrorText();
        var name = new TextBox { Header = "Username", MaxLength = 64, CornerRadius = new CornerRadius(8), MinWidth = 320, IsSpellCheckEnabled = false };
        var shown = Col(12);
        Button link = null!;
        link = Secondary("Make an invite link instead", () => _ = MakeLink(), icon: Symbol.Link).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left);
        async Task MakeLink()
        {
            link.IsEnabled = false;
            error.Text = "";
            try
            {
                var code = await model.Call(c => c.TeamInviteLink(account));
                shown.Children.Clear();
                shown.Children.Add(AccountPage.QrImage(code, 200, "Invite code").Also(i => i.HorizontalAlignment = HorizontalAlignment.Left));
                shown.Children.Add(Card(T(code, 13, mono: true).Also(t => t.IsTextSelectionEnabled = true), 12));
                shown.Children.Add(Row(8,
                    Secondary("Copy invite", () => model.Copy(code, "Invite"), icon: Symbol.Copy),
                    Secondary("Share invite", () => Share(code), icon: Symbol.Share)));
                shown.Children.Add(Muted("It works once, for 7 days, for someone new to Plaintext: signing up with it invites them to your team, and verifies the two of you to each other.", 12));
            }
            catch (Exception e) { error.Text = Text.Error(e); }
            finally { link.IsEnabled = true; }
        }
        return Ask("Invite to your team", Col(12, name, Muted("They join from Team in their own Plaintext.", 12), link, shown), "Invite", error, async () =>
        {
            var u = name.Text.Trim().ToLowerInvariant();
            await model.Call(c => c.TeamInvite(account, u));
            model.Flash($"Invited {u}.");
        }, () => name.Text.Trim().Length > 0, name);
    }

    /// <summary>Windows' Share window, for an invite.</summary>
    void Share(string text)
    {
        var hwnd = MainWindow.Instance.Hwnd;
        try
        {
            var manager = DataTransferManagerInterop.GetForWindow(hwnd);
            TypedEventHandler<DataTransferManager, DataRequestedEventArgs> requested = null!;
            requested = (m, e) =>
            {
                m.DataRequested -= requested;
                e.Request.Data.Properties.Title = "Plaintext team invite";
                e.Request.Data.SetText(text);
            };
            manager.DataRequested += requested;
            DataTransferManagerInterop.ShowShareUIForWindow(hwnd);
        }
        catch (Exception) { model.Say("Windows couldn't open its Share window. Copy the invite instead."); }
    }

    /// <summary>
    /// Remove someone from the team, and from the vaults you own that list them (with a new key), if you like. A retry
    /// after a failure carries on with what's left.
    /// </summary>
    async Task Remove(string username)
    {
        // One at a time: a second click while the vaults load would open a second dialog, which XAML refuses.
        if (removing) return;
        removing = true;
        try { await RemoveDialog(username); }
        finally { removing = false; }
    }

    async Task RemoveDialog(string username)
    {
        var ids = await model.Call(c => c.TeamVaults(account, username));
        var removal = new TeamRemoval(username, [.. ids.Select(id => (id, model.Vault(account, id) is { } v ? Text.VaultName(v) : Text.VaultName("")))],
            () => model.Call(c => c.RemoveTeamMember(account, username)),
            id => model.Call(c => c.Revoke(account, id, username)));
        var names = T($"Also remove them from {removal.Names} (each gets a new key)");
        var also = new CheckBox { Content = names, IsChecked = true };
        var error = SharingPage.ErrorText();
        var d = SharingPage.Sheet(Root, $"Remove {username}?", Col(12, T(Leaving), removal.Vaults.Count > 0 ? also : null, error), "Remove", error, async () =>
        {
            var vaults = also.IsChecked == true;
            try { model.Flash(await removal.Run(vaults)); }
            finally
            {
                if (removal.Removed) _ = Load();
                model.Reload();
                names.Text = $"Also remove them from {removal.Names} (each gets a new key)";
            }
            return true;
        }, () => true);
        await d.ShowAsync();
    }

    /// <summary>A vault for the team: made, then its Share sheet, to add members with a role.</summary>
    async Task TeamVault()
    {
        var error = SharingPage.ErrorText();
        var name = new TextBox { Header = "Name", CornerRadius = new CornerRadius(8), MinWidth = 320 };
        string? made = null;
        var d = SharingPage.Sheet(Root, "New team vault", Col(12, name, error), "Create", error, async () =>
        {
            var n = name.Text.Trim();
            made = await model.Call(c => c.CreateVault(account, n));
            model.Reload();
            return true;
        }, () => name.Text.Trim().Length > 0);
        name.TextChanged += (_, _) => d.IsPrimaryButtonEnabled = name.Text.Trim().Length > 0;
        name.Loaded += (_, _) => name.Focus(FocusState.Programmatic);
        await d.ShowAsync();
        // One dialog at a time: Share opens once this one is gone.
        if (made != null) await SharingPage.ShareVault(model, Root, account, made);
    }

    /// <summary>How many people the team pays for. Once it pays, Stripe charges or credits the difference at once.</summary>
    Task Seats(TeamInfo t)
    {
        var min = (uint)Math.Max(1, t.Members.Length);
        var seats = PeopleBox(Math.Max(t.Asked, t.Seats));
        return Ask("Seats", Col(12, seats, Muted(t.Paid && t.Bought
                ? "Your card is charged or credited the difference right away. Remove someone first to go below the people in it."
                : "What paying for the team buys. Remove someone first to go below the people in it.", 12)),
            "Save", SharingPage.ErrorText(), async () =>
            {
                var s = People(seats, min)!.Value;
                await model.Call(c => c.SetTeamSeats(account, s));
            }, () => People(seats, min) != null, seats);
    }

    /// <summary>Hand the team to another member.</summary>
    Task HandOver(TeamInfo t, TeamMemberInfo[] others)
    {
        var pick = SharingPage.Choice("New owner", others.Select(m => m.Username).ToArray(), u => u);
        return Ask("Hand over the team", Col(12, pick.Box,
                Muted($"They manage it from then on.{(t.Bought ? " Its subscription keeps billing your card until they subscribe themselves, and it's cancelled then." : "")}", 12)),
            "Hand over", SharingPage.ErrorText(), async () =>
            {
                var u = pick.Value;
                await model.Call(c => c.SetTeamOwner(account, u));
                model.Flash($"{u} owns the team now.");
            }, () => true);
    }
}
