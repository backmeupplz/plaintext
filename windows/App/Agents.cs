using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Agents (UI.md "Agents"): each account's agents, a row each with its access in a line, when it was last used and its
/// off switch, opening the agent's own page: its access per vault with Change and Remove, more vaults, its child agents,
/// its activity and Remove agent. New agent takes a name, a checklist of vaults each with what it may see and change, an
/// expiry, then shows its key once.
/// </summary>
sealed class AgentsPage
{
    readonly Model model;
    readonly Border host = new();
    readonly Dictionary<string, AgentInfo[]> agents = [];
    /// <summary>Agents this account has verified (one it makes is pinned then, on any of its devices). Only these are given vaults: the server alone could list a stranger as yours.</summary>
    readonly Dictionary<string, HashSet<string>> verified = [];
    readonly Dictionary<string, string> errors = [];
    /// <summary>Each account's latest read: an older one finishing after it doesn't overwrite what it read.</summary>
    readonly Dictionary<string, int> reads = [];
    string shown = "";
    /// <summary>The vaults when the agents were read: leaving one (from the sidebar, say) takes it from them too, so they're read again.</summary>
    string vaults;
    /// <summary>The agent whose page is open, and the older activity its Load more brought (and whether still more waits).</summary>
    (string Account, string Name)? open;
    (AgentEvent[] Events, bool More) older = (Array.Empty<AgentEvent>(), false);

    public AgentsPage(Model model)
    {
        this.model = model;
        vaults = Vaults();
        foreach (var a in model.Accounts) _ = Load(a.Id);
        Refresh();
    }

    string Vaults() => string.Join(",", model.Vaults.Select(v => v.AccountId + "/" + v.Id + v.Name + v.Role + string.Join("/", v.Members)));

    public UIElement View => host;

    async Task Load(string account)
    {
        var read = reads[account] = reads.GetValueOrDefault(account) + 1;
        try
        {
            var got = await model.Call(c =>
            {
                var l = c.Agents(account);
                return (l, l.Where(x => c.IsVerified(account, x.Name)).Select(x => x.Name).ToHashSet());
            });
            if (reads[account] != read) return;
            (agents[account], verified[account]) = got;
            errors.Remove(account);
        }
        catch (Exception e)
        {
            if (reads[account] != read) return;
            errors[account] = Text.Error(e);
        }
        Refresh();
    }

    static string Sig(AgentPolicy p) => $"{p.Contents}{p.Changes}{string.Join("\u001f", p.Tags)}{p.Ask}{p.Compare}";

    static string Sig(AgentInfo x) => $"{x.Name}{x.Disabled}{x.Organizer}{x.LastActive}{x.MoreActivity}"
        + string.Join(";", x.Access.Select(y => $"{y.VaultId}{y.VaultName}{y.Role}{y.Expires}{Sig(y.Policy)}"))
        + string.Join(";", x.Activity.Select(e => e.Seq))
        + string.Join(";", x.Children.Select(c => $"{c.Name}{string.Join("\u001f", c.Items)}{c.Level}{c.Expires}{c.LastActive}{c.Ask}"));

    (AgentInfo Agent, bool Verified)? Find(string account, string name) =>
        agents.TryGetValue(account, out var l) && Model.Listed(l).FirstOrDefault(a => a.Name == name) is { } ag
            ? (ag, verified.GetValueOrDefault(account)?.Contains(name) == true) : null;

    /// <summary>Drawn again only when what it shows changed, so a sync doesn't close an open menu.</summary>
    public void Refresh()
    {
        if (Vaults() is var vs && vs != vaults)
        {
            vaults = vs;
            foreach (var a in model.Accounts) _ = Load(a.Id);
        }
        // Removed, here or elsewhere, or its account signed out: back to the list.
        if (open is var (oa, on) && (model.Account(oa) == null || (agents.ContainsKey(oa) && Find(oa, on) == null))) Close();
        var now = string.Join("|", model.Accounts.Select(a => a.Id + ":" + (agents.TryGetValue(a.Id, out var l)
                ? string.Join(",", l.Select(x => Sig(x) + verified.GetValueOrDefault(a.Id)?.Contains(x.Name))) : "-") + errors.GetValueOrDefault(a.Id)))
            + vaults + string.Join(",", model.Running.Where(r => r.StartsWith("agent/")))
            + $"|{open}|{string.Join(",", older.Events.Select(e => e.Seq))}{older.More}";
        if (now == shown) return;
        shown = now;
        // Drawn again in place: the same view keeps where it was scrolled to (Load more is at the bottom).
        var view = open?.ToString() ?? "";
        var y = host.Child is ScrollViewer old && view == drawn ? old.VerticalOffset : 0;
        drawn = view;
        var page = open is var (account, name) && Find(account, name) is var (ag, mine) ? AgentView(account, ag, mine) : List();
        // Once: the page is kept between visits, and Loaded comes again each time it's shown.
        if (y > 0) { void Restore(object _, RoutedEventArgs __) { page.Loaded -= Restore; page.ChangeView(null, y, null, true); } page.Loaded += Restore; }
        host.Child = page;
    }

    /// <summary>Which view <see cref="host"/> shows: the open agent, or "" for the list.</summary>
    string drawn = "";

    void Open(string account, string name) { open = (account, name); older = (Array.Empty<AgentEvent>(), false); shown = ""; Refresh(); }

    void Close() { open = null; older = (Array.Empty<AgentEvent>(), false); shown = ""; }

    ScrollViewer List()
    {
        var col = Col(12, Title(L("Agents"), 26),
            Muted(L("An agent is an account for a script or an AI assistant. It reaches only the vaults you give it, and asks you in the Inbox when it needs more.")));
        foreach (var a in model.Accounts)
        {
            col.Children.Add(Label(model.Accounts.Length > 1 ? Text.AccountLabel(a.Server, a.Username) : L("Your agents")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (errors.TryGetValue(a.Id, out var err)) col.Children.Add(ErrorNote(err));
            else if (!agents.TryGetValue(a.Id, out var list)) col.Children.Add(Skeleton("agents/" + a.Id));
            else if (Model.Listed(list) is { Length: > 0 } listed)
            {
                var rows = Col(0);
                foreach (var ag in listed) rows.Children.Add(AgentRow(a.Id, ag, verified.GetValueOrDefault(a.Id)?.Contains(ag.Name) == true));
                col.Children.Add(Card(rows, 4));
            }
            else col.Children.Add(Muted(L("No agents on this account yet.")));
            col.Children.Add(Secondary(L("New agent"), () => _ = NewAgent(a), icon: Symbol.Add).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        }
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, L("Agents"));
        return Page(col, 680);
    }

    /// <summary>An agent's row: its name, its access in a line, when it was last used, its switch; it opens its page.</summary>
    UIElement AgentRow(string account, AgentInfo ag, bool mine)
    {
        var access = ag.Access switch
        {
            [] => L("No vaults"),
            [var x] => $"{Text.VaultName(x.VaultName)} · {Lower(Text.Level(x.Policy.Contents))}{Text.PolicyRest(x.Policy, null, false)}",
            var l => Lf("{n} vaults", ("n", l.Length)),
        };
        if (ag.Children.Length > 0) access += " · " + Lf("{n} child agents", ("n", ag.Children.Length));
        var used = ag.Disabled ? L("Turned off") : !mine ? L("Not verified") : Text.LastUsed(ag.LastActive);
        var row = Spread(Row(12, Glyph("\uE99A", 18, ag.Disabled ? P.Muted : P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center),
                Col(0, T(ag.Name, 15, semibold: true), Muted(access, 12), Muted(used, 12))),
            Glyph("\uE76C", 12, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center));
        return Spread(SharingPage.RowButton(row, $"{ag.Name}, {access}, {used}", () => Open(account, ag.Name)), Switch(account, ag).Also(s => s.Margin = new Thickness(8, 0, 12, 0)));
    }

    /// <summary>Its on/off switch: off is for good, so it asks first.</summary>
    ToggleSwitch Switch(string account, AgentInfo ag)
    {
        var key = $"agent/{account}/{ag.Name}";
        var on = new ToggleSwitch { IsOn = !ag.Disabled, IsEnabled = !ag.Disabled && !model.Running.Contains(key), OnContent = L("On"), OffContent = L("Off"), MinWidth = 0, VerticalAlignment = VerticalAlignment.Center };
        AutomationProperties.SetName(on, Lf("{name} on", ("name", ag.Name)));
        var text = ag.Children.Length switch
        {
            0 => L("Its key stops working everywhere. This can't be undone; make a new agent if you need one again."),
            1 => L("Its key stops working everywhere, and its child agent goes too, with its copies. This can't be undone; make a new agent if you need one again."),
            _ => L("Its key stops working everywhere, and its child agents go too, with their copies. This can't be undone; make a new agent if you need one again."),
        };
        on.Toggled += async (_, _) =>
        {
            if (on.IsOn) return;
            if (await Confirm(host.XamlRoot, Lf("Turn off {name}?", ("name", ag.Name)), text, L("Turn off")))
                model.Act(key, async () => { try { await model.Call(c => c.DisableUser(account, ag.Name)); } finally { await Load(account); } });
            else on.IsOn = true;
        };
        return on;
    }

    /// <summary>The agent's page: whether it's on, its access per vault, more vaults, its child agents, what it did lately, and Remove.</summary>
    ScrollViewer AgentView(string account, AgentInfo ag, bool mine)
    {
        var key = $"agent/{account}/{ag.Name}";
        var busy = model.Running.Contains(key);
        var managed = model.Shareable(account);
        var col = Col(12, Icon(BackSymbol, L("Agents"), () => { Close(); Refresh(); }).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left),
            Title(ag.Name, 26),
            Card(Spread(Col(2, T(ag.Disabled ? L("Turned off") : L("On"), 15), Muted(Text.LastUsed(ag.LastActive), 12)), Switch(account, ag)), 14));
        if (!ag.Disabled && !mine)
            col.Children.Add(T(L("Not verified on this PC, so it can't be given a vault here. If you made it on another device, give it access there."), 12, P.Warn));

        // Its access, a row per vault; one this account manages has Change and Remove.
        col.Children.Add(Label(L("Access")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        if (ag.Access.Length == 0) col.Children.Add(Muted(L("It has no vaults of yours.")));
        else
        {
            var rows = Col(12);
            foreach (var x in ag.Access)
            {
                var vault = Text.VaultName(x.VaultName);
                var actions = !ag.Disabled && managed.Any(v => v.Id == x.VaultId)
                    ? Row(4, Link(L("Change"), () => _ = ChangeAccess(account, ag, x)).Also(b => b.IsEnabled = !busy),
                        Link(L("Remove"), () => _ = Revoke(account, ag.Name, x)).Also(b => { b.Foreground = P.Danger; b.IsEnabled = !busy; }))
                    : null;
                rows.Children.Add(Spread(Col(0, T(vault, 15), Muted(Text.Policy(x.Policy, x.Expires, tagLine: true), 12)), actions));
            }
            col.Children.Add(Card(rows, 14));
        }
        if (!ag.Disabled && mine && managed.Where(v => ag.Access.All(x => x.VaultId != v.Id)).ToArray() is { Length: > 0 } more)
            col.Children.Add(Secondary(L("Give access to more vaults"), () => _ = GiveAccess(account, ag, more), !busy, Symbol.Add).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        foreach (var p in Text.Enforced) col.Children.Add(Muted(Lookup(p), 12));

        // The child agents it made, each reading only copies of a few of its items (DESIGN "Agents").
        if (ag.Children.Length > 0)
        {
            col.Children.Add(Label(L("Child agents")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var rows = Col(12);
            foreach (var c in ag.Children) rows.Children.Add(Child(account, c));
            col.Children.Add(Card(rows, 14));
            col.Children.Add(Muted(Lf("{name} made these for its scripts. Each reads only up-to-date copies of the items listed.", ("name", ag.Name)), 12));
            col.Children.Add(Muted(Lf("They never get more than {name} may, and stop when {name}'s own access ends.", ("name", ag.Name)), 12));
        }

        // What it did, from the logs of the vaults you own, newest first, a page at a time.
        col.Children.Add(Label(L("Activity")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        var (events, moreActivity) = Model.Activity(ag, older.Events, older.More);
        var actKey = key + "/activity";
        if (events.Length == 0) col.Children.Add(Muted(L("Nothing yet. What it opens, uses and changes in your vaults shows here.")));
        else
        {
            var rows = Col(10);
            foreach (var e in events) rows.Children.Add(Col(0, T(e.Text, 14).Also(t => t.IsTextSelectionEnabled = true), Muted($"{Text.VaultName(e.VaultName)} · {Text.When(e.Ts)}", 12)));
            col.Children.Add(Card(rows, 14));
            var actBusy = model.Running.Contains(actKey);
            var buttons = Wrap(8);
            if (moreActivity) buttons.Children.Add(Secondary(L("Load more"), () => LoadMore(account, ag.Name, events[^1].Seq), !actBusy));
            buttons.Children.Add(Secondary(L("Clear activity"), () => _ = ClearActivity(account, ag.Name), !actBusy).Also(b => b.Foreground = P.Danger));
            col.Children.Add(buttons);
        }
        col.Children.Add(Muted(L("What it used comes from Plaintext's own tools. Code of its own could leave that out."), 12));

        // Remove, at the bottom, asked first: its key stops working and it leaves every vault this account manages.
        col.Children.Add(Secondary(L("Remove agent"), () => _ = Remove(account, ag), !busy, Symbol.Delete)
            .Also(b => { b.Foreground = P.Danger; b.HorizontalAlignment = HorizontalAlignment.Center; b.Margin = new Thickness(0, 16, 0, 0); }));
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, ag.Name);
        return Page(col, 680);
    }

    /// <summary>A child agent's row: its name, items, level, expiry and last use, and Remove. There's no off switch apart
    /// from that: a child turned off can't come back, so the server deletes its copies with it (DESIGN "Agents").</summary>
    UIElement Child(string account, ChildAgent c)
    {
        var items = c.Items.Length == 0 ? L("No items") : string.Join(", ", c.Items);
        var line = Text.Level(c.Level) + (c.Ask ? " · " + L("asks you first") : "") + (c.Expires is ulong e ? " · " + Lf("until {date}", ("date", Text.Day(e))) : "") + " · " + Text.LastUsed(c.LastActive);
        var key = $"agent/{account}/{c.Name}";
        var rm = Icon(Symbol.Delete, Lf("Remove {name}", ("name", c.Name)), () => _ = RemoveChild(account, c.Name), P.Danger).Also(b => { b.IsEnabled = !model.Running.Contains(key); b.VerticalAlignment = VerticalAlignment.Center; });
        return Spread(Col(0, T(c.Name, 15), Muted(items, 12), Muted(line, 12)), rm);
    }

    async Task RemoveChild(string account, string name)
    {
        if (!await Confirm(host.XamlRoot, Lf("Remove {name}?", ("name", name)), L("Its key stops working everywhere and its copies are deleted. This can't be undone."), L("Remove"))) return;
        model.Act($"agent/{account}/{name}", async () =>
        {
            try
            {
                await model.Call(c => c.RemoveChild(account, name));
                model.Flash(Lf("Removed {name}", ("name", name)));
            }
            finally { await Load(account); }
        });
    }

    void LoadMore(string account, string name, ulong before) => model.Act($"agent/{account}/{name}/activity", async () =>
    {
        var page = await model.Call(c => c.AgentActivity(account, name, before));
        if (open != (account, name)) return;
        older = (older.Events.Concat(page.Events).ToArray(), page.More);
        Refresh();
    });

    async Task ClearActivity(string account, string name)
    {
        if (!await Confirm(host.XamlRoot, Lf("Clear {name}'s activity?", ("name", name)), L("It's deleted for good from the vaults you own.\n\nEach vault's own activity notes that you cleared it."), L("Clear"))) return;
        model.Act($"agent/{account}/{name}/activity", async () =>
        {
            await model.Call(c => c.ClearAgentActivity(account, name));
            if (open == (account, name)) older = (Array.Empty<AgentEvent>(), false);
            model.Flash(L("Activity cleared"));
            await Load(account);
        });
    }

    async Task Remove(string account, AgentInfo ag)
    {
        var managed = model.Shareable(account);
        var vaults = ag.Access.Where(x => managed.Any(v => v.Id == x.VaultId)).Select(x => (x.VaultId, Text.VaultName(x.VaultName))).ToArray();
        // Whole sentences, one after another.
        var text = vaults.Length switch
        {
            0 => L("Its key stops working everywhere."),
            1 => Lf("Its key stops working everywhere, and {vault} gets a new key.", ("vault", vaults[0].Item2)),
            var k => Lf("Its key stops working everywhere, and the {n} vaults it's in get new keys.", ("n", k)),
        };
        text += ag.Children.Length switch
        {
            0 => "",
            1 => " " + L("Its child agent goes too, with its copies."),
            var k => " " + Lf("Its {n} child agents go too, with their copies.", ("n", k)),
        };
        text += " " + L("This can't be undone.");
        if (!await Confirm(host.XamlRoot, Lf("Remove {name}?", ("name", ag.Name)), text, L("Remove"))) return;
        model.Act($"agent/{account}/{ag.Name}", async () =>
        {
            try
            {
                var failed = await model.RemoveAgent(account, ag.Name, ag.Disabled, vaults);
                model.Flash(failed.Length == 0 ? Lf("Removed {name}", ("name", ag.Name))
                    : Lf("{name} is off, but taking it out of {vaults} failed: try Remove again", ("name", ag.Name), ("vaults", string.Join(", ", failed))));
                model.Reload();
            }
            finally { await Load(account); }
        });
    }

    async Task Revoke(string account, string agent, AgentAccess x)
    {
        var vault = Text.VaultName(x.VaultName);
        if (!await Confirm(host.XamlRoot, Lf("Take {vault} away from {name}?", ("vault", vault), ("name", agent)), L("The vault gets a new key, so its key can't open anything added from now on."), L("Remove from vault"))) return;
        model.Act($"agent/{account}/{agent}", async () =>
        {
            try
            {
                await model.Call(c => c.Revoke(account, x.VaultId, agent));
                model.Reload();
                model.Flash(Lf("Removed {name} from {vault}", ("name", agent), ("vault", vault)));
            }
            finally { await Load(account); }
        });
    }

    /// <summary>When it expires: the current date first ("Until …") when it has one, then the usual choices.</summary>
    static SharingPage.Picker<ulong?> Expiry(ulong? current)
    {
        var options = Model.Expiries.Select(e => Model.ExpiresAt(e.Seconds)).ToList();
        var names = Model.Expiries.Select(e => e.Name).ToList();
        if (current is ulong c) { options.Insert(0, c); names.Insert(0, Lf("Until {date}", ("date", Text.Day(c)))); }
        var box = new ComboBox { Header = L("Expires"), ItemsSource = names, SelectedIndex = 0, MinWidth = 220 };
        return new SharingPage.Picker<ulong?>(box, [.. options]);
    }

    /// <summary>What an agent may see and change in one vault, its tags, Ask me first and Let it compare values.</summary>
    sealed class Access
    {
        readonly ComboBox see, change;
        readonly TextBox tags;
        readonly ToggleSwitch ask, compare;
        public readonly StackPanel View;

        /// <summary>An organizer (made so, #1551) sees names only whatever this says, so that can't be changed here.</summary>
        public Access(Model model, AgentPolicy p, bool organizer)
        {
            see = new ComboBox { Header = L("Can see"), ItemsSource = Text.See.Select(Lookup).ToList(), SelectedIndex = organizer ? 0 : (int)p.Contents, IsEnabled = !organizer, MinWidth = 220 };
            change = new ComboBox { Header = L("Can change"), ItemsSource = Text.Changes.Select(Lookup).ToList(), SelectedIndex = (int)p.Changes, MinWidth = 220 };
            var seeHelp = Muted(Lookup(Text.SeeHelp[see.SelectedIndex]), 12);
            var changeHelp = Muted(Lookup(Text.ChangesHelp[change.SelectedIndex]), 12);
            tags = new TextBox { Header = L("Only items tagged (optional)"), Text = string.Join(", ", p.Tags), CornerRadius = new CornerRadius(8) };
            ask = new ToggleSwitch { Header = L("Ask me first"), IsOn = p.Ask, OnContent = L("On"), OffContent = L("Off") };
            // Only with names only: where it may use secrets, it could compare a value it chose with the others'.
            compare = new ToggleSwitch { Header = L("Let it compare values"), IsOn = p.Compare && see.SelectedIndex == 0, IsEnabled = see.SelectedIndex == 0, OnContent = L("On"), OffContent = L("Off") };
            see.SelectionChanged += (_, _) =>
            {
                seeHelp.Text = Lookup(Text.SeeHelp[Math.Max(0, see.SelectedIndex)]);
                compare.IsEnabled = see.SelectedIndex == 0;
                if (see.SelectedIndex != 0) compare.IsOn = false;
            };
            change.SelectionChanged += (_, _) => changeHelp.Text = Lookup(Text.ChangesHelp[Math.Max(0, change.SelectedIndex)]);
            View = Col(8, Col(2, see, seeHelp), Col(2, change, changeHelp), Editor.TagField(model, tags),
                Col(2, ask, Muted(L("Each time it starts, it waits for you to allow it in your Inbox"), 12)),
                Col(2, compare, Muted(L("With names only, it sees fingerprints instead of values. It can tell which items share a password, never what it is."), 12)));
        }

        public AgentPolicy Policy => new(
            (AgentContents)Math.Clamp(see.SelectedIndex, 0, 2),
            (AgentChanges)Math.Clamp(change.SelectedIndex, 0, 3),
            Model.TypedTags(tags.Text),
            ask.IsOn,
            compare.IsOn && see.SelectedIndex == 0);

        /// <summary><paramref name="f"/> each time any of it changes.</summary>
        public void OnChange(Action f)
        {
            see.SelectionChanged += (_, _) => f();
            change.SelectionChanged += (_, _) => f();
            tags.TextChanged += (_, _) => f();
            ask.Toggled += (_, _) => f();
            compare.Toggled += (_, _) => f();
        }
    }

    /// <summary>The vaults, none ticked yet, each opening to its own access; and the ticked ones' grants.</summary>
    (UIElement View, Func<VaultGrant[]> Ticked) Checklist(VaultInfo[] vaults, bool organizer, Action changed)
    {
        var rows = new List<(VaultInfo Vault, CheckBox Box, Access Access)>();
        var col = Col(8);
        foreach (var v in vaults)
        {
            var a = new Access(model, Model.StartPolicy, organizer);
            var box = new CheckBox { Content = Text.VaultName(v) };
            var summary = Muted(L("Not given"), 12);
            var x = new Expander { Header = Col(0, box, summary), Content = a.View, HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch };
            void Update()
            {
                summary.Text = box.IsChecked == true ? Text.Policy(a.Policy, null, false) : L("Not given");
                changed();
            }
            box.Checked += (_, _) => { x.IsExpanded = true; Update(); };
            box.Unchecked += (_, _) => Update();
            a.OnChange(Update);
            rows.Add((v, box, a));
            col.Children.Add(x);
        }
        return (col, () => [.. rows.Where(r => r.Box.IsChecked == true).Select(r => new VaultGrant(r.Vault.Id, r.Access.Policy))]);
    }

    /// <summary>Change what an agent may do in one vault (Remove, on the page's row, takes it away).</summary>
    async Task ChangeAccess(string account, AgentInfo ag, AgentAccess x)
    {
        var error = SharingPage.ErrorText();
        var a = new Access(model, x.Policy, ag.Organizer);
        var expiry = Expiry(x.Expires);
        ContentDialog d = null!;
        var saving = false;
        bool Changed() => !saving && (!Model.Same(a.Policy, x.Policy) || expiry.Value != x.Expires);
        d = SharingPage.Sheet(host.XamlRoot, Lf("{name} in {vault}", ("name", ag.Name), ("vault", Text.VaultName(x.VaultName))),
            Col(12, a.View, expiry.Box, Muted(L("Taking away all its changes gives the vault a new key, as when someone is removed."), 12), error), L("Save"), error, async () =>
            {
                var (p, until) = (a.Policy, expiry.Value);
                saving = true;
                try { await model.Call(c => c.SetAgentAccess(account, x.VaultId, ag.Name, p, until)); }
                finally { saving = false; model.Reload(); _ = Load(account); }
                model.Flash(Lf("Changed what {name} may do", ("name", ag.Name)));
                return true;
            }, Changed);
        a.OnChange(() => d.IsPrimaryButtonEnabled = Changed());
        expiry.Box.SelectionChanged += (_, _) => d.IsPrimaryButtonEnabled = Changed();
        await d.ShowAsync();
    }

    /// <summary>More vaults for an agent: the same checklist as New agent's.</summary>
    async Task GiveAccess(string account, AgentInfo ag, VaultInfo[] vaults)
    {
        var error = SharingPage.ErrorText();
        ContentDialog? d = null;
        var saving = false;
        Func<VaultGrant[]> ticked = () => [];
        (var list, ticked) = Checklist(vaults, ag.Organizer, () => { if (d != null) d.IsPrimaryButtonEnabled = !saving && ticked().Length > 0; });
        var expiry = Expiry(null);
        d = SharingPage.Sheet(host.XamlRoot, Lf("More vaults for {name}", ("name", ag.Name)),
            Col(12, Muted(L("Tick the vaults it may use, and open each to choose what it may do there.")), list, expiry.Box, error), L("Give access"), error, async () =>
            {
                var (grants, until) = (ticked(), expiry.Value);
                saving = true;
                try { await model.Call(c => { foreach (var g in grants) c.SetAgentAccess(account, g.VaultId, ag.Name, g.Policy, until); }); }
                finally { saving = false; model.Reload(); _ = Load(account); }
                model.Flash(Lf("Gave {name} more vaults", ("name", ag.Name)));
                return true;
            }, () => !saving && ticked().Length > 0);
        await d.ShowAsync();
    }

    /// <summary>Name, the vaults it may use (each with its access), expiry; then the key, shown once, with how to use it. Nothing closes it then but Done.</summary>
    async Task NewAgent(AccountInfo a)
    {
        var owned = model.Shareable(a.Id);
        var error = SharingPage.ErrorText();
        var name = new TextBox { Header = L("Name"), PlaceholderText = "deploy-bot", CornerRadius = new CornerRadius(8) };
        ContentDialog? d = null;
        string? key = null;
        var creating = false;
        Func<VaultGrant[]> ticked = () => [];
        (var checks, ticked) = Checklist(owned, false, () => Update());
        var expiry = Expiry(null);
        var form = Col(12, name, Label(L("Vaults")),
            owned.Length == 0 ? Muted(L("Make another vault to share first. The one made when you signed up can't be shared: it holds the login for your Plaintext account."))
                : Col(8, Muted(L("Tick the vaults it may use, and open each to choose what it may do there."), 12), checks),
            expiry.Box, Col(6, [.. Text.Enforced.Select(p => Muted(Lookup(p), 12))]));
        var result = Col(12).Also(c => c.Visibility = Visibility.Collapsed);
        d = SharingPage.Sheet(host.XamlRoot, L("New agent"), Col(12, form, result, error), L("Create"), error, async () =>
        {
            if (key != null) return true; // Done
            // Read here: the controls belong to this thread, the call runs on another.
            var (n, grants, until) = (name.Text.Trim().ToLowerInvariant(), ticked(), expiry.Value);
            var epoch = model.Epoch;
            NewAgentKey made;
            creating = true;
            try { made = await model.Call(c => c.CreateAgentWith(a.Id, n, grants, until)); }
            catch (Exception x) when (model.Epoch != epoch && x is PlaintextException.Locked or PlaintextException.Network or PlaintextException.Server) { LockedMeanwhile(); return true; }
            finally { creating = false; }
            // A lock meanwhile closed the dialog: the server made the agent, with its vaults, and its key can't be shown again.
            if (model.Epoch != epoch) { LockedMeanwhile(); return true; }
            void LockedMeanwhile() => model.AfterUnlock(a.Id, Lf("Plaintext locked while it made the agent {name}, so its key was never shown. If {name} is on the Agents page, remove it there, and make a new agent if you need one.", ("name", n)));
            key = made.Key;
            var blind = grants.All(g => g.Policy.Contents == AgentContents.Names);
            form.Visibility = Visibility.Collapsed;
            result.Children.Add(Label(L("Agent key")));
            result.Children.Add(Card(T(key, 14, mono: true).Also(t => t.IsTextSelectionEnabled = false), 12));
            result.Children.Add(Secondary(L("Copy"), () => model.Copy(key, L("Agent key")), icon: Symbol.Copy).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            if (made.Warning is { } w) result.Children.Add(Note(Lookup(w)));
            result.Children.Add(Muted(Lf("This is the only time it's shown. Store it where the agent runs; anyone with it acts as {name}.", ("name", n)), 12));
            result.Children.Add(Label(L("Use it")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            var env = $"$env:PLAINTEXT_SERVER = \"{a.Server}\"\n$env:PLAINTEXT_AGENT_KEY = \"…\"\n";
            // Names only everywhere: an assistant gets the Plaintext MCP server and nothing else. After --% PowerShell (5.1
            // too) passes the rest as typed, so the empty --tools and the JSON's quotes reach claude.
            var code = blind
                ? env + "claude --% -p \"Tidy up my vaults\" --tools \"\" --strict-mcp-config --allowedTools mcp__plaintext --mcp-config \"{\\\"mcpServers\\\":{\\\"plaintext\\\":{\\\"command\\\":\\\"plaintext\\\",\\\"args\\\":[\\\"mcp\\\"]}}}\""
                : env + "$env:API_TOKEN = \"pt://Vault/Item/password\"\nplaintext run -- powershell -File .\\deploy.ps1";
            result.Children.Add(Card(T(code, 12, mono: true).Also(t => t.IsTextSelectionEnabled = true), 12));
            if (blind)
                foreach (var p in L("It sees names only, so give the assistant only the Plaintext MCP server (command plaintext, argument mcp, with the first two variables), as above.\n\nGive it no shell or file access: with a shell it could use the key to read contents.").Split("\n\n"))
                    result.Children.Add(Muted(p, 12));
            else
            {
                result.Children.Add(Muted(L("plaintext run swaps each pt:// reference in the environment for the secret."), 12));
                result.Children.Add(Muted(L("For an AI assistant, add the MCP server: command plaintext, argument mcp, with the first two variables."), 12));
            }
            result.Visibility = Visibility.Visible;
            d!.PrimaryButtonText = L("Done");
            d.CloseButtonText = "";
            d.DefaultButton = ContentDialogButton.None; // a stray Enter doesn't close the only view of the key
            model.Reload();
            _ = Load(a.Id);
            return false;
        }, Ready);
        bool Ready() => key != null || (!creating && Ffi.ValidUsername(name.Text.Trim().ToLowerInvariant()) && ticked().Length > 0);
        // Not while the key shows: it can't be seen again.
        d.Closing += (_, e) => { if (key != null && e.Result != ContentDialogResult.Primary && !model.Locked) e.Cancel = true; };
        void Update() { if (d != null) d.IsPrimaryButtonEnabled = Ready(); }
        name.TextChanged += (_, _) => Update();
        name.Loaded += (_, _) => name.Focus(FocusState.Programmatic);
        Update();
        await d.ShowAsync();
    }
}
