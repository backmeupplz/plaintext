using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using uniffi.plaintext_ffi;
using Windows.ApplicationModel.DataTransfer;
using Windows.Foundation;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// An account's People page (UI.md "People"), as the web app has it: *Add people*, its team and payment, then everyone
/// it has to do with, or one person of them. Read as it's opened and after each change here, never drawn by a sync.
/// Windows has no app store between us and paying, so paying always shows.
/// </summary>
sealed class PeopleScreen
{
    static string Leaving => L("They keep the team’s cover for as long as they were in it, up to 30 days, then their own plan applies. Their items stay theirs.");

    readonly Model model;
    readonly string account, back;
    readonly Action close;
    readonly Border host = new(), body = new();
    readonly ScrollViewer view;
    PeoplePage? page;
    string? error;
    /// <summary>Whose page is open, or null for everyone.</summary>
    string? person;
    /// <summary>The Verify page, kept while it's open so a sync redrawing doesn't stop its camera.</summary>
    VerifyPage? verify;
    bool drawnBusy, removing;

    /// <param name="back">What Back goes to.</param>
    public PeopleScreen(Model model, string account, string back, Action close)
    {
        (this.model, this.account, this.back, this.close) = (model, account, back, close);
        host.Child = view = Ui.Page(body, 680);
        host.Loaded += (_, _) => { if (page != null || error != null) _ = Load(); }; // back on screen
        Build();
        _ = Load();
    }

    public UIElement View => host;

    XamlRoot Root => host.XamlRoot;

    string Key => $"people/{account}";

    /// <summary>A change is on its way: one at a time, since lowering or taking away someone's access replaces a vault's key.</summary>
    bool Busy => Rekeying || model.Running.Any(r => r == Key || r.StartsWith($"raise/{account}/"));
    bool Rekeying => model.Running.Any(r => r.StartsWith($"revoke/{account}/"));

    public void Refresh()
    {
        if (verify != null) { verify.Refresh(); return; }
        if (model.Account(account) == null) { close(); return; } // locked or signed out
        if (Busy != drawnBusy) Build();
    }

    // Reads can overlap (a change's own, and the one as the page comes back on screen): only the latest one draws.
    int loads;

    async Task Load()
    {
        var n = ++loads;
        PeoplePage? p = null;
        string? e = null;
        try { p = await model.Call(c => c.PeoplePage(account)); }
        catch (Exception x) { e = Text.Error(x); }
        if (n != loads) return;
        (page, error) = (p ?? page, e);
        Build();
    }

    void Build()
    {
        var at = Focused();
        drawnBusy = Busy;
        var col = Col(12, Icon(BackSymbol, person != null ? L("People") : back, person != null ? CloseUser : close).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        if (person != null) UserPart(col, person); else Everyone(col);
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, person ?? L("People"));
        // Waiting, it takes no more clicks but keeps the keyboard's place, which disabled buttons would lose.
        col.IsHitTestVisible = !drawnBusy;
        body.Child = col;
        if (at != null) FocusOn(at);
    }

    // ----- The keyboard's place, kept as the page is drawn again: its buttons go by what they say -----

    static string Name(Control c) => AutomationProperties.GetAutomationId(c) is { Length: > 0 } id ? id : AutomationProperties.GetName(c) is { Length: > 0 } n ? n : (c as ContentControl)?.Content as string ?? "";

    string? Focused()
    {
        if (host.XamlRoot == null || FocusManager.GetFocusedElement(host.XamlRoot) is not Control c) return null;
        for (DependencyObject? o = c; o != null; o = VisualTreeHelper.GetParent(o)) if (o == body) return Name(c);
        return null;
    }

    /// <summary>Its button, or the page's first one (Back) if it's gone.</summary>
    void FocusOn(string name)
    {
        body.UpdateLayout();
        var all = HomeScreen.Descendants(body).OfType<Control>().Where(c => c is Button or HyperlinkButton or ComboBox).ToList();
        (all.Find(c => Name(c) == name) ?? all.FirstOrDefault())?.Focus(FocusState.Programmatic);
    }

    // ----- Everyone -----

    void Everyone(StackPanel col)
    {
        col.Children.Add(Title(L("People"), 26));
        if (model.Account(account) is { } a) col.Children.Add(Muted(Text.AccountLabel(a.Server, a.Username), 14));
        if (Unread(col) is not { } p) return;
        col.Children.Add(Primary(L("Add people"), () => Dialogs.Run(model, () => AddPeople(p))).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; }));
        if (p.Teams is { } teams) TeamPart(col, teams);
        foreach (var (group, title) in new[] { (PersonGroup.Team, L("In your team")), (PersonGroup.Invited, L("Invited")), (PersonGroup.Other, p.Teams != null ? L("Other people") : null), (PersonGroup.Disabled, L("Disabled")) })
        {
            var some = p.People.Where(x => x.Group == group).ToArray();
            OpenLink[] links = group == PersonGroup.Invited ? p.Links : [];
            if (some.Length + links.Length == 0) continue;
            if (title != null) col.Children.Add(Heading(title));
            col.Children.Add(Card(Col(0, [.. some.Select(PersonRowView), .. links.Select(l => LinkRow(l, p.Teams?.Team?.Name))]), 4));
        }
        if (p.People.Length + p.Links.Length == 0) col.Children.Add(Muted(L("Nobody here yet. Add people to share your vaults with them.")));
        if (p.Teams?.Team is { IsOwner: true } t) col.Children.Add(Danger(L("Delete team"), () => Dialogs.Run(model, () => Delete(t))).Also(b => b.Margin = new Thickness(0, 12, 0, 0)));
    }

    /// <summary>The page as it was last read, or null: then what says why not, or that it's on its way, is in <paramref name="col"/>.</summary>
    PeoplePage? Unread(StackPanel col)
    {
        if (error != null)
        {
            col.Children.Add(ErrorNote(error));
            col.Children.Add(Secondary(L("Try again"), () => _ = Load()).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            return null;
        }
        if (page == null) col.Children.Add(Skeleton(Key));
        return page;
    }

    static TextBlock Heading(string text) => Label(text).Also(l => l.Margin = new Thickness(0, 8, 0, 0));

    UIElement PersonRowView(PersonRow p)
    {
        var about = Text.Person(p, false);
        var judged = !p.IsAgent && p.Group != PersonGroup.Disabled;
        var row = Spread(Col(0, T(p.Username, 15), about.Length > 0 ? Muted(about, 12) : null, judged && !p.Verified ? T(L("Not verified yet"), 12, P.Warn) : null).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
            judged && p.Verified ? Glyph("\uE8FB", 14, P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center) : null,
            Glyph(Chevron, 12, P.Muted).Also(g => { g.VerticalAlignment = VerticalAlignment.Center; g.Margin = new Thickness(8, 0, 0, 0); }));
        var says = new[] { p.Username, about, judged ? p.Verified ? L("Verified") : L("Not verified yet") : "" }.Where(x => x.Length > 0);
        return SharingPage.RowButton(row, string.Join(", ", says), () => OpenUser(p.Username)).Also(b => AutomationProperties.SetAutomationId(b, "person/" + p.Username));
    }

    /// <summary>An invite link nobody has used yet: until when it works and what it gives, with Copy link and Take back.</summary>
    UIElement LinkRow(OpenLink l, string? team)
    {
        var about = Text.OpenLink(l, team);
        var actions = Wrap(8,
            l.Link is { } link ? Secondary(L("Copy link"), () => model.Copy(link, L("Invite"))).Also(b => { AutomationProperties.SetAutomationId(b, "copy/" + l.Id); AutomationProperties.SetHelpText(b, about); }) : null,
            Danger(L("Take back"), () => Dialogs.Run(model, () => TakeBack(l))).Also(b => { AutomationProperties.SetAutomationId(b, "back/" + l.Id); AutomationProperties.SetHelpText(b, about); }));
        return Col(8, Col(0, T(L("Invite link"), 15), Muted(about, 12)), actions).Also(c => c.Margin = new Thickness(12, 8, 12, 8));
    }

    async Task TakeBack(OpenLink l)
    {
        if (await Confirm(Root, L("Take this invite link back?"), L("Nobody can sign up with it any more."), L("Take back")))
            Do(c => c.TakeBackInvite(account, l.Id), L("Took the invite link back."));
    }

    void OpenUser(string name)
    {
        person = name;
        Build();
        view.ChangeView(null, 0, null, true);
        FocusOn(L("People"));
    }

    /// <summary>Back from someone's page to everyone, on their row.</summary>
    void CloseUser()
    {
        var name = person;
        person = null;
        Build();
        FocusOn("person/" + name);
    }

    /// <summary>The team, its seats and payment: the owner's; a member's team and Leave; an invitee's Join and Decline.</summary>
    void TeamPart(StackPanel col, TeamState state)
    {
        col.Children.Add(Heading(L("Team")));
        foreach (var i in state.Invites)
            col.Children.Add(Card(Col(10, Line(Lf("{owner}’s team {team} invites you.", ("owner", i.Owner)), i.Name), Row(8,
                Primary(L("Join"), () => Dialogs.Run(model, () => Join(i))).Also(b => { b.MinWidth = 120; AutomationProperties.SetName(b, Lf("Join {owner}'s team {team}", ("owner", i.Owner), ("team", i.Name))); }),
                Secondary(L("Decline"), () => Do(c => c.DeclineTeam(account, i.Team), Lf("Declined {owner}’s team {team}.", ("owner", i.Owner), ("team", i.Name)), i.Team)).Also(b => { b.MinWidth = 120; AutomationProperties.SetName(b, Lf("Decline {owner}'s team {team}", ("owner", i.Owner), ("team", i.Name))); }))), 14));
        var t = state.Team;
        if (t == null)
        {
            if (state.Invites.Length > 0) return;
            col.Children.Add(Muted(L("Pay for your family or team: one person pays for everyone’s plan, and nobody can see anyone else’s items.")));
            col.Children.Add(Secondary(L("Make a team"), () => Dialogs.Run(model, NewTeam), icon: Symbol.People).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            return;
        }
        var date = t.Until is ulong until ? Text.DayOr(until) : "";
        if (!t.IsOwner)
        {
            col.Children.Add(Line(t.Until == null ? Lf("You’re in {owner}’s team {team}, not paid for yet.", ("owner", t.Owner))
                : t.Paid ? Lf("You’re in {owner}’s team {team}, paid until {date}.", ("owner", t.Owner), ("date", date))
                : Lf("You’re in {owner}’s team {team}, its payment ran out on {date}.", ("owner", t.Owner), ("date", date)), t.Name));
            // A former owner whose card still pays for it (a handover) manages that subscription, and leaving cancels it.
            if (Https(t.Manage) is { } m) col.Children.Add(Web(Lf("Manage subscription at {host}", ("host", m.Host)), m));
            col.Children.Add(Danger(L("Leave team"), () => Dialogs.Run(model, () => Leave(t))));
            return;
        }
        var seats = Text.Seats(t);
        col.Children.Add(Line(t.Until == null ? Lf("{team}: {seats}, not paid for yet.", ("seats", seats))
            : t.Paid ? Lf("{team}: {seats}, paid until {date}.", ("seats", seats), ("date", date))
            : Lf("{team}: {seats}, its payment ran out on {date}.", ("seats", seats), ("date", date)), t.Name));
        col.Children.Add(Muted(L("You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year."), 12));
        if (t.Until == null) col.Children.Add(Muted(L("Once it’s paid for, invite the people it pays for."), 12));
        if (Https(t.Checkout) is { } pay) col.Children.Add(Web(Lf("Pay for {n} seats at {host}", ("n", t.Asked), ("host", pay.Host)), pay));
        if (Https(t.Manage) is { } manage) col.Children.Add(Web(Lf("Manage subscription at {host}", ("host", manage.Host)), manage));
        col.Children.Add(Secondary(L("Seats"), () => Dialogs.Run(model, () => Seats(t)), icon: Symbol.People).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
    }

    // ----- One person -----

    /// <summary>Someone's page: every vault they're in with their role there, and what you can do about them.</summary>
    void UserPart(StackPanel col, string name)
    {
        col.Children.Add(Title(name, 26));
        if (Unread(col) is not { } page) return;
        if (page.People.FirstOrDefault(x => x.Username == name) is not { } p)
        {
            col.Children.Add(Muted(L("They’re not on your People page any more.")));
            return;
        }
        if (Text.Person(p, true) is { Length: > 0 } about) col.Children.Add(Muted(about));
        if (Rekeying) col.Children.Add(Working(L("Replacing the vault key…")));
        if (!p.IsAgent)
        {
            if (p.Verified) col.Children.Add(Row(6, Glyph("\uE8FB", 14, P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center), T(L("Verified"), 13, P.Accent)));
            else
            {
                col.Children.Add(Note(L("Verify them first if you can, so your server can’t swap their key for its own.")));
                col.Children.Add(Secondary(L("Verify"), () => ShowVerify(name)).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; AutomationProperties.SetName(b, Lf("Verify {name}", ("name", name))); }));
            }
            col.Children.Add(Heading(L("Vaults they can open")));
            var theirs = p.Vaults.Where(v => v.Role != null).ToArray();
            if (theirs.Length == 0) col.Children.Add(Muted(L("You share no vault with them.")));
            else col.Children.Add(Card(Col(0, [.. theirs.Select(v => VaultRow(name, v))]), 4));
            if (theirs.Any(v => v.Manage)) col.Children.Add(Muted(L("Lowering someone’s access replaces the vault key, as removing them does."), 12));
            if (!p.Disabled && p.Vaults.Any(v => v.Role == null))
                col.Children.Add(Primary(L("Share a vault"), () => Dialogs.Run(model, () => AddPeople(page, p))).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; }));
        }
        if (page.Teams?.Team is { IsOwner: true } team && (p.Member != null || p.Group == PersonGroup.Invited))
        {
            col.Children.Add(Heading(L("Team")));
            col.Children.Add(Wrap(8,
                p.Member != null ? Secondary(L("Hand over the team"), () => Dialogs.Run(model, () => HandOver(team, name)), icon: Symbol.Switch) : null,
                p.Member != null ? Danger(L("Remove from team"), () => Dialogs.Run(model, () => Remove(name))) : null,
                p.Group == PersonGroup.Invited ? Secondary(L("Cancel invite"), () => Do(c => c.TeamUninvite(account, name), Lf("{name} isn’t invited any more.", ("name", name)))) : null));
        }
        if (!page.Admin) return;
        col.Children.Add(Heading(L("Account")));
        col.Children.Add(p.Disabled
            ? Wrap(8,
                Secondary(L("Enable"), () => Do(c => c.EnableUser(account, name), Lf("{name} can sign in again.", ("name", name)))).Also(b => AutomationProperties.SetName(b, Lf("Enable {name}", ("name", name)))),
                Danger(L("Delete"), () => { if (model.Store.SecretKey(account) == null) model.Say(Model.LostKey); else Dialogs.Run(model, () => DeleteUser(p)); }).Also(b => AutomationProperties.SetName(b, Lf("Delete {name}", ("name", name)))))
            : Danger(L("Disable"), () => Dialogs.Run(model, () => Disable(p))).Also(b => AutomationProperties.SetName(b, Lf("Disable {name}", ("name", name)))));
    }

    /// <summary>A vault they're in: their role there, changed where it stands if you manage it, when it ends, and Remove.</summary>
    UIElement VaultRow(string name, PersonVault v)
    {
        var (title, role) = (Text.VaultName(v.Name), v.Role!.Value);
        var ends = v.Expires is not ulong e ? null
            : e > (ulong)DateTimeOffset.UtcNow.ToUnixTimeSeconds() ? Lf("until {date}", ("date", Text.Day(e))) : Lf("expired {date}", ("date", Text.Day(e)));
        var says = string.Join(" · ", new[] { v.Manage ? null : Text.RoleName(role), ends }.Where(x => x != null));
        var actions = v.Manage ? Row(4,
            SharingPage.RoleBox(role, Lf("Access to {vault}", ("vault", title)), true, r => { if (Busy) Build(); else SharingPage.Change(model, account, v.Id, title, name, role, r, v.Expires, Load); }),
            Link(L("Remove"), () => { if (!Busy) SharingPage.Remove(model, Root, account, v.Id, title, name, role, Load); }).Also(b => { b.Foreground = P.Danger; AutomationProperties.SetName(b, Lf("Remove from {vault}", ("vault", title))); }))
            .Also(r => r.VerticalAlignment = VerticalAlignment.Center) : null;
        return Spread(Col(2, T(title, 15, semibold: true), says.Length > 0 ? Muted(says, 12) : null).Also(c => c.VerticalAlignment = VerticalAlignment.Center), actions)
            .Also(g => { g.Padding = new Thickness(12, 8, 4, 8); g.MinHeight = 52; });
    }

    void ShowVerify(string name)
    {
        verify = new VerifyPage(model, account, name, done: () =>
        {
            verify = null;
            host.Child = view;
            FocusOn(L("People"));
            Refresh();
            _ = Load();
        });
        host.Child = verify.View;
    }

    /// <summary>One change, its error on the banner, then the page again. <paramref name="answered"/>: the team whose invite it answers, off the Inbox then too. Refused, it may be gone: the sync finds out.</summary>
    void Do(Action<PlaintextApp> call, string done, string? answered = null)
    {
        if (Busy) return;
        model.Act(Key, async () =>
        {
            try
            {
                await model.Call(call);
                if (answered != null) model.DropInbox(account, answered);
                model.Flash(done);
            }
            catch when (answered != null)
            {
                model.SyncAll();
                throw;
            }
            finally
            {
                model.Reload(); // joining brings the team's plan
                await Load();
            }
        });
    }

    async Task Disable(PersonRow p)
    {
        if (await Confirm(Root, Lf("Disable {name}?", ("name", p.Username)),
            p.IsAgent ? L("The agent can’t sign in any more. You can enable it again here, or delete it.")
                : L("They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account.") + "\n\n"
                    + L("This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back."),
            L("Disable")))
            Do(c => c.DisableUser(account, p.Username), Lf("Disabled {name}.", ("name", p.Username)));
    }

    /// <summary>The admin deletes someone's disabled account for good, with the admin's own password.</summary>
    async Task DeleteUser(PersonRow p)
    {
        var error = SharingPage.ErrorText();
        var password = Password(L("Password"), "", _ => { });
        var body = Col(12,
            T(p.IsAgent ? Lf("This deletes the agent {name} for good, so its key never works again. Nobody can undo this.", ("name", p.Username))
                : Lf("This deletes {name}’s account for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults they share stay with the other members. Nobody can undo this or recover the data.", ("name", p.Username))),
            password,
            Muted(Lf("Enter your own password, the one for {name}, to confirm.", ("name", model.Account(account)?.Username)), 12),
            error);
        body.MaxWidth = 440;
        var d = SharingPage.Sheet(Root, Lf("Delete {name}?", ("name", p.Username)), body, L("Delete"), error, async () =>
        {
            var pw = password.Password;
            var sk = model.Store.SecretKey(account) ?? throw new UserError(Model.LostKey);
            await model.Call(c =>
            {
                c.DeleteUser(account, p.Username, sk, pw);
                try { c.Sync(account); } catch (PlaintextException) { } // or your vaults list them until the next sync
            });
            password.Password = "";
            model.Flash(Lf("Deleted {name}", ("name", p.Username)));
            return true;
        }, () => password.Password.Length > 0);
        password.PasswordChanged += (_, _) => d.IsPrimaryButtonEnabled = password.Password.Length > 0;
        password.Loaded += (_, _) => password.Focus(FocusState.Programmatic);
        if (await d.ShowAsync() != ContentDialogResult.Primary) return;
        CloseUser();
        await Load();
    }

    // ----- Add people -----

    /// <summary>
    /// By username or with an invite link, the vaults to share with them at once, and a seat in your team, buying one when
    /// none is free. With <paramref name="to"/> (someone's page), only vaults for them.
    /// </summary>
    async Task AddPeople(PeoplePage p, PersonRow? to = null)
    {
        if (Busy) return;
        var team = to == null && p.Teams?.Team is { IsOwner: true } own ? own : null;
        var buy = p.Seat == Seat.Buy;
        string? invite = null;
        var sending = false;
        ContentDialog d = null!;
        var error = SharingPage.ErrorText();
        var mode = to == null && p.Link ? new RadioButtons { MaxColumns = 2, Items = { L("By username"), L("With a link") }, SelectedIndex = 0 }.Also(m => AutomationProperties.SetName(m, L("How to add them"))) : null;
        var find = to == null ? new PersonField(model, account, error) : null;
        var seat = new CheckBox { Content = T(Lf("Give them a seat in {team}", ("team", team?.Name))), IsChecked = buy || p.Seat == Seat.Free, IsEnabled = buy || p.Seat == Seat.Free };
        // The vaults you can share, each with what they get: the first choice is nothing.
        var vaults = (to != null ? to.Vaults.Where(v => v.Role == null).Select(v => (v.Id, v.Name)) : model.Shareable(account).Select(v => (v.Id, v.Name))).Select(v =>
        {
            var box = new ComboBox { ItemsSource = AddSomeone.Roles.Select(r => Text.RoleName(r)).Prepend(L("No access")).ToList(), SelectedIndex = 0, MinWidth = 140 };
            AutomationProperties.SetName(box, Lf("Access to {vault}", ("vault", Text.VaultName(v.Name))));
            return (v.Id, Name: Text.VaultName(v.Name), Box: box);
        }).ToList();
        VaultPick[] Picks() => [.. vaults.Where(v => v.Box.SelectedIndex > 0).Select(v => new VaultPick(v.Id, AddSomeone.Roles[v.Box.SelectedIndex - 1]))];
        bool ByLink() => mode?.SelectedIndex == 1;
        bool Seated() => team != null && seat.IsChecked == true;
        bool Ready() => invite != null || (!sending && (ByLink() || ((to != null || find!.Found != null) && (Seated() || Picks().Length > 0))));

        var linkNote = Muted(L("For someone new to Plaintext: they sign up with it, and the two of you are verified to each other. It works once, for 7 days."));
        var joins = Muted(L("They join from People in their own Plaintext."), 12);
        var later = Muted(L("They get the vaults the next time you open Plaintext after they sign up. Until then, whoever has the link can use it, so send it only to them."), 12);
        var price = Muted(L("One more seat costs $0.99 a month or $3.49 a year on Plaintext Cloud. Your card is charged for it right away."));
        var form = Col(12, mode, find?.View, linkNote,
            team == null ? null : p.Seat == Seat.Unpaid ? Muted(L("Once it’s paid for, invite the people it pays for."), 12) : seat,
            team != null && p.Seat == Seat.Full ? Muted(Lf("No seat is free in {team}. Remove someone, cancel an invite or add seats first.", ("team", team.Name)), 12) : null,
            joins,
            vaults.Count > 0 && to == null ? Heading(L("Vaults to share")) : null,
            vaults.Count > 0 ? Col(8, [.. vaults.Select(v => Spread(T(v.Name, 15).Also(t => t.VerticalAlignment = VerticalAlignment.Center), v.Box))]) : null,
            later);
        var made = Col(12);

        void Update()
        {
            if (invite != null) return;
            static Visibility If(bool yes) => yes ? Visibility.Visible : Visibility.Collapsed;
            var (link, seated) = (ByLink(), Seated());
            if (find != null) ((FrameworkElement)find.View).Visibility = If(!link);
            linkNote.Visibility = If(link);
            joins.Visibility = If(seated);
            later.Visibility = If(link && Picks().Length > 0);
            price.Visibility = If(seated && buy);
            d.PrimaryButtonText = seated && buy ? L("Add a seat and invite") : link ? L("Make an invite link") : seated ? L("Invite") : L("Share");
            // Enter anywhere in the dialog presses the default button; only the button itself buys.
            d.DefaultButton = seated && buy ? ContentDialogButton.None : ContentDialogButton.Primary;
            d.IsPrimaryButtonEnabled = Ready();
        }

        d = SharingPage.Sheet(Root, to != null ? Lf("Share with {name}", ("name", to.Username)) : L("Add people"), Col(12, form, made, error), L("Share"), error, async () =>
        {
            if (invite != null) { model.Copy(invite, L("Invite")); return false; } // Copy invite: the dialog stays
            // Read here: the controls belong to this thread, the call runs on another.
            var (link, name, seated, picks) = (ByLink(), to?.Username ?? find!.Found, Seated(), Picks());
            uint? seats = seated && buy ? p.NextSeats : null; // money is only ever charged by "Add a seat and invite"
            sending = true;
            try
            {
                if (link) invite = await model.Call(c => c.AddByLink(account, seated, seats, picks));
                else await model.Call(c => c.AddPerson(account, name!, seated, seats, picks));
            }
            catch (Exception)
            {
                _ = Load(); // what did work shows behind it, a seat bought too: the next try doesn't buy another
                throw;
            }
            finally
            {
                sending = false;
                model.Reload();
            }
            if (invite == null)
            {
                model.Flash(seated ? Lf("Invited {name}.", ("name", name)) : Lf("Shared with {name}.", ("name", name)));
                return true;
            }
            form.Visibility = price.Visibility = Visibility.Collapsed;
            made.Children.Add(AccountPage.QrImage(invite, 200, L("Invite code")).Also(i => i.HorizontalAlignment = HorizontalAlignment.Center));
            made.Children.Add(Card(T(invite, 13, mono: true).Also(t => t.IsTextSelectionEnabled = true), 12));
            made.Children.Add(Muted(L("Send it to them yourself. They scan the code with Plaintext as they create their account, or paste it there."), 12));
            made.Children.Add(Secondary(L("Share invite"), () => Share(invite), icon: Symbol.Share).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            d.PrimaryButtonText = L("Copy invite");
            d.DefaultButton = ContentDialogButton.Primary;
            d.CloseButtonText = L("Done");
            return false;
        }, Ready);
        // Under what scrolls, so what the button costs is never out of sight.
        var scroll = (UIElement)d.Content;
        d.Content = null;
        Grid.SetRow(price, 1);
        price.Margin = new Thickness(0, 12, 0, 0);
        d.Content = new Grid { RowDefinitions = { new RowDefinition(), new RowDefinition { Height = GridLength.Auto } }, Children = { scroll, price } };
        if (mode != null) mode.SelectionChanged += (_, _) => { error.Text = ""; Update(); };
        if (find != null)
        {
            find.Changed += Update;
            // After the dialog's own pick, By username, which comes once it has loaded.
            find.Input.Loaded += (_, _) => d.DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => find.Input.Focus(FocusState.Programmatic));
        }
        foreach (var v in vaults) v.Box.SelectionChanged += (_, _) => Update();
        seat.Checked += (_, _) => Update();
        seat.Unchecked += (_, _) => Update();
        Update();
        if (await d.ShowAsync() == ContentDialogResult.Primary || invite != null) await Load();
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
                e.Request.Data.Properties.Title = L("Invite");
                e.Request.Data.SetText(text);
            };
            manager.DataRequested += requested;
            DataTransferManagerInterop.ShowShareUIForWindow(hwnd);
        }
        catch (Exception) { model.Say(L("Windows couldn't open its Share window. Copy the invite instead.")); }
    }

    // ----- The team -----

    /// <summary>A sentence with the team's name in it, set off as the web app does.</summary>
    static TextBlock Line(string text, string name)
    {
        var t = T("");
        var at = text.IndexOf("{team}", StringComparison.Ordinal);
        if (at < 0) { t.Inlines.Add(new Run { Text = text }); return t; }
        t.Inlines.Add(new Run { Text = text[..at] });
        t.Inlines.Add(new Run { Text = L10n.Rtl ? L10n.Isolate(name) : name, FontWeight = FontWeights.SemiBold }); // isolated, as Lf does
        t.Inlines.Add(new Run { Text = text[(at + "{team}".Length)..] });
        return t;
    }

    /// <summary>Rust passes on only Stripe's pages on Stripe's own host; this keeps it to https, as Plan does.</summary>
    static Uri? Https(string? url) => url != null && Uri.TryCreate(url, UriKind.Absolute, out var u) && u.Scheme == "https" ? u : null;

    static HyperlinkButton Web(string text, Uri uri) => new() { Content = text, NavigateUri = uri, Padding = new Thickness(0, 4, 0, 4) };

    static Button Danger(string text, Action onClick) =>
        Secondary(text, onClick).Also(b => { b.Content = T(text, 14, P.Danger); b.HorizontalAlignment = HorizontalAlignment.Left; });

    async Task Join(TeamInviteInfo i)
    {
        if (await Confirm(Root, Lf("Join {owner}'s team {team}?", ("owner", i.Owner), ("team", i.Name)), L("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it."), L("Join"), danger: false))
            Do(c => c.JoinTeam(account, i.Team), Lf("You’re in {owner}’s team {team} now.", ("owner", i.Owner), ("team", i.Name)), i.Team);
    }

    async Task Leave(TeamInfo t)
    {
        var paying = t.Bought ? " " + L("Your subscription for it is cancelled, so it runs out unless its owner subscribes.") : "";
        if (await Confirm(Root, Lf("Leave {owner}'s team {team}?", ("owner", t.Owner), ("team", t.Name)), L("It keeps paying for your plan for as long as you were in it, up to 30 days, then your own plan applies. Your items stay yours.") + paying, L("Leave team")))
            Do(c => c.LeaveTeam(account), Lf("You’ve left {team}.", ("team", t.Name)));
    }

    async Task Delete(TeamInfo t)
    {
        if (await Confirm(Root, Lf("Delete {team}?", ("team", t.Name)), L("Its subscription is cancelled, and everyone in it keeps its cover for as long as they were in it, up to 30 days. Nobody's items or vaults change."), L("Delete team")))
            Do(c => c.DeleteTeam(account), Lf("{team} is deleted.", ("team", t.Name)));
    }

    /// <summary>How many people, from <paramref name="min"/> to 100 000; null while it's something else.</summary>
    static uint? People(TextBox b, uint min) => uint.TryParse(b.Text.Trim(), out var n) && n >= min && n <= 100_000 ? n : null;

    static TextBox PeopleBox(uint value) => new()
    {
        Header = L("People"),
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
        if (await d.ShowAsync() != ContentDialogResult.Primary) return;
        model.Reload();
        await Load();
    }

    /// <summary>Make a team: its name and how many people it pays for, the owner included.</summary>
    Task NewTeam()
    {
        var name = new TextBox { Header = L("Name"), MaxLength = 64, CornerRadius = new CornerRadius(8), MinWidth = 320 };
        var seats = PeopleBox(2);
        return Ask(L("Make a team"), Col(12,
                Muted(L("For your family or team. You pay for everyone’s plan, and nobody can see anyone else’s items.")),
                name, seats, Muted(L("You count as one. On Plaintext Cloud each costs $0.99 a month or $3.49 a year."), 12)),
            L("Make team"), SharingPage.ErrorText(), async () =>
            {
                // Read here: the controls belong to this thread, the call runs on another.
                var (n, s) = (name.Text.Trim(), People(seats, 1)!.Value);
                await model.Call(c => c.CreateTeam(account, n, s));
            }, () => name.Text.Trim().Length > 0 && People(seats, 1) != null, name, seats);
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
        var names = T(Lf("Also remove them from {vaults} (each gets a new key)", ("vaults", removal.Names)));
        var also = new CheckBox { Content = names, IsChecked = true };
        var error = SharingPage.ErrorText();
        var d = SharingPage.Sheet(Root, Lf("Remove {name}?", ("name", username)), Col(12, T(Leaving), removal.Vaults.Count > 0 ? also : null, error), L("Remove"), error, async () =>
        {
            var vaults = also.IsChecked == true;
            try { model.Flash(await removal.Run(vaults)); }
            catch (Exception) when (removal.Removed)
            {
                _ = Load();
                throw;
            }
            finally
            {
                model.Reload();
                names.Text = Lf("Also remove them from {vaults} (each gets a new key)", ("vaults", removal.Names));
            }
            return true;
        }, () => true);
        if (await d.ShowAsync() == ContentDialogResult.Primary) await Load();
    }

    /// <summary>How many people the team pays for. Once it pays, Stripe charges or credits the difference at once.</summary>
    Task Seats(TeamInfo t)
    {
        var min = (uint)Math.Max(1, t.Members.Length);
        var seats = PeopleBox(Math.Max(t.Asked, t.Seats));
        return Ask(L("Seats"), Col(12, seats, Muted(t.Paid && t.Bought
                ? L("Your card is charged or credited the difference right away. Remove someone first to go below the people in it.")
                : L("What paying for the team buys. Remove someone first to go below the people in it."), 12)),
            L("Save"), SharingPage.ErrorText(), async () =>
            {
                var s = People(seats, min)!.Value;
                await model.Call(c => c.SetTeamSeats(account, s));
            }, () => People(seats, min) != null, seats);
    }

    /// <summary>Hand the team to a member.</summary>
    Task HandOver(TeamInfo t, string name) =>
        Ask(Lf("Hand over the team to {name}?", ("name", name)),
            T(L("They manage it from then on.") + (t.Bought ? " " + L("Its subscription keeps billing your card until they subscribe themselves, and it’s cancelled then.") : "")).Also(x => x.MaxWidth = 440),
            L("Hand over"), SharingPage.ErrorText(), async () =>
            {
                await model.Call(c => c.SetTeamOwner(account, name));
                model.Flash(Lf("{name} owns the team now.", ("name", name)));
            }, () => true);
}
