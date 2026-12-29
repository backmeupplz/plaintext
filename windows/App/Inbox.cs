using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// The Inbox: your agents' sessions waiting at a vault set to Ask me first (Allow, Turn down), then teams inviting you
/// (Join, Decline), items people sent (Save to vault, Dismiss) and your agents' access requests (Give access to a vault…, Send an item…, Dismiss), newest
/// first, read with every sync (the sessions also every 30 seconds).
/// </summary>
sealed class InboxPage
{
    readonly Model model;
    readonly Border host = new();
    Button? refresh;
    string shown = "";

    public InboxPage(Model model)
    {
        this.model = model;
        Refresh();
    }

    public UIElement View => host;

    static string NoShareableVault => L("Make another vault to share first. Your Account vault can't be shared: it holds the login for your Plaintext account.");

    /// <summary>Drawn again only when what it shows changed, so a sync doesn't close an open menu.</summary>
    public void Refresh()
    {
        var now = string.Join("|", model.Accounts.Select(a => a.Id + ":" + string.Join(",", model.Inbox(a.Id).Select(e => e.Id + e.Verified)) + "/" + string.Join(",", model.Approvals(a.Id).Select(x => x.Id + x.VaultName))))
            + string.Join(",", model.Vaults.Select(v => v.Id + v.Name + v.Role + string.Join("/", v.WithAccess))) + string.Join(",", model.Running.Where(r => r.StartsWith("inbox/")));
        if (refresh != null) refresh.IsEnabled = !model.Syncing; // in place: redrawing would close an open menu
        if (now == shown) return;
        shown = now;
        refresh = Icon(Symbol.Refresh, L("Check for new (F5)"), () => model.SyncAll(asked: true)).Also(b => b.IsEnabled = !model.Syncing);
        var col = Col(12, Spread(Title(L("Inbox"), 26), refresh));
        if (model.Accounts.All(a => model.Inbox(a.Id).Length == 0 && model.Approvals(a.Id).Length == 0))
        {
            col.Children.Add(Col(16, Glyph("", 40, P.Muted).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
                T(L("Items people send you and your agents’ requests show up here."), 14, P.Muted).Also(t => t.TextAlignment = TextAlignment.Center))
                .Also(c => c.Margin = new Thickness(24, 64, 24, 24)));
        }
        foreach (var a in model.Accounts)
        {
            var entries = model.Inbox(a.Id);
            var asks = model.Approvals(a.Id);
            if (entries.Length == 0 && asks.Length == 0) continue;
            if (model.Accounts.Length > 1) col.Children.Add(Label(Text.AccountLabel(a.Server, a.Username)).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            foreach (var x in asks) col.Children.Add(Approval(a.Id, x));
            foreach (var e in entries) col.Children.Add(Entry(a.Id, e));
        }
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, L("Inbox"));
        host.Child = Page(col, 680);
    }

    /// <summary>
    /// One of your agents' sessions waiting to be let into a vault that asks you first: Allow (for up to 12 hours, while
    /// that session lasts) or Turn down (for that session).
    /// </summary>
    UIElement Approval(string account, AgentApproval x)
    {
        var key = $"inbox/{account}/{x.Id}";
        var busy = model.Running.Contains(key);
        // None: this PC hasn't opened the vault, so it can't name it.
        var vault = x.VaultName.Length > 0 ? Text.VaultName(x.VaultName) : null;
        var col = Col(10, Spread(Row(6, Glyph("\uE99A", 16, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center),
                    T(x.Agent, 15, semibold: true),
                    Muted(L("your agent"), 12).Also(t => t.VerticalAlignment = VerticalAlignment.Center)),
                Muted(Text.When(x.Asked), 12).Also(t => t.VerticalAlignment = VerticalAlignment.Center)),
            T(vault != null
                ? Lf("A new session of {name} wants to open {vault} and checks with you first. Allow it only if you just started it, or expected it to run now.", ("name", x.Agent), ("vault", vault))
                : Lf("A new session of {name} wants to open a vault and checks with you first. Allow it only if you just started it, or expected it to run now.", ("name", x.Agent))));
        if (x.Session.Length > 0) col.Children.Add(Muted(Lf("Session {code}: the agent shows the same code where it waits.", ("code", x.Session)), 12).Also(t => t.IsTextSelectionEnabled = true));
        void Answer(bool allow) => model.Act(key, async () =>
        {
            var answered = await model.AnswerApproval(account, x.Id, allow);
            model.Flash((answered, allow, vault) switch
            {
                (false, _, _) => Lf("{name}'s session isn't waiting any more", ("name", x.Agent)),
                (true, true, string v) => Lf("{name} can open {vault} in this session", ("name", x.Agent), ("vault", v)),
                (true, true, null) => Lf("{name} can open a vault in this session", ("name", x.Agent)),
                (true, false, _) => Lf("Turned down {name}'s session", ("name", x.Agent)),
            });
        });
        col.Children.Add(Wrap(8, Primary(L("Allow"), () => Answer(true), !busy),
            Secondary(L("Turn down"), () => Answer(false), !busy).Also(b => b.Foreground = P.Danger)));
        return Card(col, 14);
    }

    UIElement Entry(string account, InboxEntry e)
    {
        var mine = Model.FromMyAgent(e);
        // One key for everything done to this entry: a second click can't save it twice, or save what's being dismissed.
        var key = $"inbox/{account}/{e.Id}";
        var busy = model.Running.Contains(key);
        var header = Spread(Row(6,
                Glyph(mine ? "" : "", 16, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center),
                T(e.From, 15, semibold: true),
                // Nobody signs a team's invite: no mark either way.
                e.Content is InboxContent.TeamInvite ? null : e.Verified ? Glyph("", 14, P.Accent).Also(g => { g.VerticalAlignment = VerticalAlignment.Center; AutomationProperties.SetName(g, L("Verified")); })
                    : T(L("not verified"), 12, P.Warn).Also(t => t.VerticalAlignment = VerticalAlignment.Center),
                mine ? Muted(L("your agent"), 12).Also(t => t.VerticalAlignment = VerticalAlignment.Center) : null),
            e.Expires is ulong x ? Muted(Lf("until {date}", ("date", Text.Day(x))), 12).Also(t => t.VerticalAlignment = VerticalAlignment.Center) : null);
        var col = Col(10, header);
        var actions = Wrap(8);
        void Dismiss() => model.Act(key, async () =>
        {
            await model.Call(c => c.DismissMessage(account, e.Id));
            model.DropInbox(account, e.Id);
            model.SyncAll();
        });
        var dismiss = Secondary(L("Dismiss"), Dismiss, !busy).Also(b => { b.Foreground = P.Danger; b.HorizontalAlignment = HorizontalAlignment.Left; });
        switch (e.Content)
        {
            case InboxContent.Item { ItemValue: var item }:
                col.Children.Add(Row(12, Icons.Tile(model, item.Title, Ffi.ItemBrand(item.Title, item.Urls, item.Kind, item.Sections), account, "", 36), Col(0, T(Text.Untitled(item.Title), 15), Muted(Text.KindName(item.Kind), 12)).Also(c => c.VerticalAlignment = VerticalAlignment.Center)));
                var save = new MenuFlyout();
                foreach (var v in model.Writable(account))
                {
                    var i = new MenuFlyoutItem { Text = Text.VaultName(v) };
                    i.Click += (_, _) => model.Act(key, async () =>
                    {
                        await model.Call(c => c.SaveFromInbox(account, e.Id, v.Id));
                        model.DropInbox(account, e.Id);
                        model.SyncAll();
                        model.Flash(Lf("Saved {name}", ("name", Text.Untitled(item.Title))));
                    });
                    save.Items.Add(i);
                }
                actions.Children.Add(new DropDownButton { Content = L("Save to vault"), Flyout = save, IsEnabled = !busy && save.Items.Count > 0, MinHeight = 40, CornerRadius = new CornerRadius(8) });
                actions.Children.Add(dismiss);
                break;
            case InboxContent.Request { Text: var text }:
                col.Children.Add(T(text).Also(t => t.IsTextSelectionEnabled = true));
                // Only your own (verified) agents ask for access; from anyone else it's a lure.
                if (!mine) col.Children.Add(Note(L("Only your own agents can ask for access, so this request can't be granted here.")));
                else
                {
                    var grant = new MenuFlyout();
                    var shareable = model.Shareable(account);
                    // Not the ones it's in already: giving it view access there would lower a writer and replace the vault key.
                    foreach (var v in shareable.Where(v => !v.WithAccess.Contains(e.From)))
                    {
                        var name = Text.VaultName(v);
                        var i = new MenuFlyoutItem { Text = Lf("{name} (can view)", ("name", name)) };
                        i.Click += (_, _) => model.Act(key, async () =>
                        {
                            // Only adds: refused when another device gave it access since this one synced, which then shows.
                            try { await model.Call(c => c.AddMember(account, v.Id, e.From, Role.Reader)); } catch { model.Reload(); throw; }
                            await model.Call(c => c.DismissMessage(account, e.Id));
                            model.DropInbox(account, e.Id);
                            model.SyncAll();
                            model.Flash(Lf("{name} can view {vault} now.", ("name", e.From), ("vault", name)));
                        });
                        grant.Items.Add(i);
                    }
                    if (shareable.Length == 0) col.Children.Add(Muted(NoShareableVault));
                    else if (grant.Items.Count == 0) col.Children.Add(Muted(Lf("{name} already has access to every vault you can share. To change what it can do, share that vault with it again from the vault's Members.", ("name", e.From))));
                    else actions.Children.Add(new DropDownButton { Content = L("Give access to a vault…"), Flyout = grant, IsEnabled = !busy, MinHeight = 40, CornerRadius = new CornerRadius(8) });
                    actions.Children.Add(Secondary(L("Send an item…"), () => _ = PickItem(account, e.From)).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
                }
                actions.Children.Add(dismiss);
                break;
            case InboxContent.TeamInvite { Name: var team }:
                col.Children.Add(T(Lf("{owner}’s team {team} invites you.", ("owner", e.From), ("team", team))));
                void Answer(Action<PlaintextApp> call, string done) => model.Act(key, async () =>
                {
                    try { await model.Call(call); }
                    catch { model.SyncAll(); throw; } // refused, it may be gone: the sync finds out
                    model.DropInbox(account, e.Id);
                    model.SyncAll();
                    model.Flash(done);
                });
                async Task Join()
                {
                    if (await Confirm(host.XamlRoot, Lf("Join {owner}'s team {team}?", ("owner", e.From), ("team", team)), L("It pays for your plan then. A subscription of your own goes on until you cancel it where you bought it."), L("Join"), danger: false))
                        Answer(c => c.JoinTeam(account, e.Id), Lf("You’re in {owner}’s team {team} now.", ("owner", e.From), ("team", team)));
                }
                actions.Children.Add(Primary(L("Join"), () => Dialogs.Run(model, Join), !busy).Also(b => AutomationProperties.SetName(b, Lf("Join {owner}'s team {team}", ("owner", e.From), ("team", team)))));
                actions.Children.Add(Secondary(L("Decline"), () => Answer(c => c.DeclineTeam(account, e.Id), Lf("Declined {owner}’s team {team}.", ("owner", e.From), ("team", team))), !busy)
                    .Also(b => AutomationProperties.SetName(b, Lf("Decline {owner}'s team {team}", ("owner", e.From), ("team", team)))));
                break;
            case InboxContent.Unreadable { Reason: var reason }:
                col.Children.Add(Note(Lookup(reason)));
                break;
        }
        if (actions.Children.Count > 0) col.Children.Add(actions);
        return Card(col, 14);
    }

    /// <summary>Pick one of an account's items to send someone (an agent that asked for it).</summary>
    async Task PickItem(string account, string to)
    {
        var error = SharingPage.ErrorText();
        var search = new TextBox { PlaceholderText = L("Search"), CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(search, L("Search"));
        var list = new ListView { SelectionMode = ListViewSelectionMode.Single, MaxHeight = 320 };
        AutomationProperties.SetName(list, L("Items"));
        void Fill()
        {
            list.Items.Clear();
            foreach (var s in model.Core.Items(account, null, search.Text, false))
            {
                var row = Row(10, Icons.Tile(model, s, 32), Col(0, T(Text.Untitled(s.Title), 14, wrap: false), Muted(Text.VaultName(s.VaultName), 12)).Also(c => c.VerticalAlignment = VerticalAlignment.Center));
                var item = new ListViewItem { Content = row, Tag = s };
                AutomationProperties.SetName(item, Text.Untitled(s.Title));
                list.Items.Add(item);
            }
        }
        var d = SharingPage.Sheet(host.XamlRoot, Lf("Send to {name}", ("name", to)), Col(10, search, list, error), L("Send"), error, async () =>
        {
            if (list.SelectedItem is not ListViewItem { Tag: ItemSummary s }) return false;
            await model.Call(c => c.SendItem(account, s.VaultId, s.Id, to, null));
            model.Flash(Lf("Sent {title} to {name}", ("title", Text.Untitled(s.Title)), ("name", to)));
            return true;
        }, () => list.SelectedItem != null);
        list.SelectionChanged += (_, _) => d.IsPrimaryButtonEnabled = list.SelectedItem != null;
        search.TextChanged += (_, _) => Fill();
        search.Loaded += (_, _) => search.Focus(FocusState.Programmatic);
        Fill();
        await d.ShowAsync();
    }
}
