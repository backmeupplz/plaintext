using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Agents: each account's agents with their vault access, expiry and last activity. New agent walks through name, vault
/// and role, and expiry, then shows its key once. Access is given and taken per vault, and an agent can be turned off.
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

    public AgentsPage(Model model)
    {
        this.model = model;
        vaults = Vaults();
        foreach (var a in model.Accounts) _ = Load(a.Id);
        Refresh();
    }

    string Vaults() => string.Join(",", model.Vaults.Select(v => v.AccountId + "/" + v.Id));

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

    /// <summary>Drawn again only when what it shows changed, so a sync doesn't close an open menu.</summary>
    public void Refresh()
    {
        if (Vaults() is var vs && vs != vaults)
        {
            vaults = vs;
            foreach (var a in model.Accounts) _ = Load(a.Id);
        }
        var now = string.Join("|", model.Accounts.Select(a => a.Id + ":" + (agents.TryGetValue(a.Id, out var l)
                ? string.Join(",", l.Select(x => $"{x.Name}{x.Disabled}{verified.GetValueOrDefault(a.Id)?.Contains(x.Name)}{x.LastActive}{string.Join(";", x.Access.Select(y => $"{y.VaultId}{y.Role}{y.Expires}"))}")) : "-") + errors.GetValueOrDefault(a.Id)))
            + string.Join(",", model.Vaults.Select(v => v.Id + v.Name + v.Role)) + string.Join(",", model.Running.Where(r => r.StartsWith("agent/")));
        if (now == shown) return;
        shown = now;
        var col = Col(12, Title("Agents", 26),
            Muted("An agent is an account for a script or an AI assistant. It reaches only the vaults you give it, and asks you in the Inbox when it needs more."));
        foreach (var a in model.Accounts)
        {
            col.Children.Add(Label(model.Accounts.Length > 1 ? Text.AccountLabel(a.Server, a.Username) : "Your agents").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (errors.TryGetValue(a.Id, out var err)) col.Children.Add(ErrorNote(err));
            else if (!agents.TryGetValue(a.Id, out var list)) col.Children.Add(new ProgressRing { IsActive = true, Width = 24, Height = 24, HorizontalAlignment = HorizontalAlignment.Left });
            else foreach (var ag in list) col.Children.Add(Agent(a.Id, ag));
            col.Children.Add(Secondary("New agent", () => _ = NewAgent(a), icon: Symbol.Add).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        }
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, "Agents");
        host.Child = Page(col, 680);
    }

    UIElement Agent(string account, AgentInfo ag)
    {
        var key = $"agent/{account}/{ag.Name}";
        var busy = model.Running.Contains(key);
        var on = new ToggleSwitch { IsOn = !ag.Disabled, IsEnabled = !ag.Disabled && !busy, OnContent = "On", OffContent = "Off", MinWidth = 0 };
        AutomationProperties.SetName(on, $"{ag.Name} on");
        on.Toggled += async (_, _) =>
        {
            if (on.IsOn) return;
            if (await Confirm(host.XamlRoot, $"Turn off {ag.Name}?", "Its key stops working everywhere. This can't be undone; make a new agent if you need one again.", "Turn off"))
                model.Act(key, async () => { try { await model.Call(c => c.DisableUser(account, ag.Name)); } finally { await Load(account); } });
            else on.IsOn = true;
        };
        var col = Col(4, Spread(Row(8, Glyph("", 18, P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center), T(ag.Name, 15, semibold: true)), on));
        var managed = model.Shareable(account);
        foreach (var x in ag.Access)
        {
            var line = Muted($"{(x.VaultName.Length == 0 ? "Untitled vault" : x.VaultName)}: {Text.RoleName(x.Role).ToLowerInvariant()}{(x.Expires is ulong e ? $", until {Text.Day(e)}" : "")}", 13).Also(t => t.VerticalAlignment = VerticalAlignment.Center);
            // Taking it away gives the vault a new key, as for a person.
            var remove = !ag.Disabled && managed.Any(v => v.Id == x.VaultId)
                ? Link("Remove", () => _ = Revoke(account, ag.Name, x)).Also(b => { b.Foreground = P.Danger; b.IsEnabled = !busy; }) : null;
            col.Children.Add(Spread(line, remove));
        }
        var mine = verified.GetValueOrDefault(account)?.Contains(ag.Name) == true;
        if (!ag.Disabled && !mine)
            col.Children.Add(T("Not verified on this PC, so it can't be given a vault here. If you made it on another device, give it access there.", 12, P.Warn));
        if (!ag.Disabled && mine)
        {
            var give = new MenuFlyout();
            foreach (var v in managed.Where(v => ag.Access.All(x => x.VaultId != v.Id)))
            {
                var sub = new MenuFlyoutSubItem { Text = Text.VaultName(v) };
                foreach (var r in new[] { Role.Reader, Role.Writer })
                {
                    var i = new MenuFlyoutItem { Text = Text.RoleName(r) };
                    i.Click += (_, _) => model.Act(key, async () =>
                    {
                        try
                        {
                            await model.Call(c => c.ShareVault(account, v.Id, ag.Name, r, null));
                            model.Reload();
                            model.Flash($"{ag.Name} can {(r == Role.Writer ? "edit" : "view")} {Text.VaultName(v)} now");
                        }
                        finally { await Load(account); }
                    });
                    sub.Items.Add(i);
                }
                give.Items.Add(sub);
            }
            if (give.Items.Count > 0)
                col.Children.Add(new DropDownButton { Content = "Give access to a vault", Flyout = give, IsEnabled = !busy, CornerRadius = new CornerRadius(8), Margin = new Thickness(0, 4, 0, 0) });
        }
        col.Children.Add(Muted(ag.LastActive is ulong t ? $"Last active {Text.When(t)}" : "Not used yet", 12));
        return Card(col, 14);
    }

    async Task Revoke(string account, string agent, AgentAccess x)
    {
        var vault = x.VaultName.Length == 0 ? "Untitled vault" : x.VaultName;
        if (!await Confirm(host.XamlRoot, $"Take {vault} away from {agent}?", "The vault gets a new key, so its key can't open anything added from now on.", "Remove from vault")) return;
        model.Act($"agent/{account}/{agent}", async () =>
        {
            try
            {
                await model.Call(c => c.Revoke(account, x.VaultId, agent));
                model.Reload();
                model.Flash($"Removed {agent} from {vault}");
            }
            finally { await Load(account); }
        });
    }

    /// <summary>Name, vault and role, expiry; then the key, shown once, with how to use it. Nothing closes it then but Done.</summary>
    async Task NewAgent(AccountInfo a)
    {
        var owned = model.Shareable(a.Id);
        var error = SharingPage.ErrorText();
        var name = new TextBox { Header = "Name", PlaceholderText = "deploy-bot", CornerRadius = new CornerRadius(8) };
        var vault = SharingPage.Choice("Vault", owned, Text.VaultName);
        var role = SharingPage.Choice("Role", [Role.Reader, Role.Writer], r => Text.RoleName(r));
        var expiry = SharingPage.Choice("Expires", Model.Expiries, e => e.Name);
        var form = Col(12, name, owned.Length == 0 ? Muted("Make another vault to share first. The one made when you signed up can't be shared: it holds the login for your Plaintext account.") : vault.Box, role.Box, expiry.Box);
        var result = Col(12).Also(c => c.Visibility = Visibility.Collapsed);
        string? key = null;
        ContentDialog d = null!;
        d = SharingPage.Sheet(host.XamlRoot, "New agent", Col(12, form, result, error), "Create", error, async () =>
        {
            if (key != null) return true; // Done
            // Read here: the controls belong to this thread, the call runs on another.
            var (n, v, r, until) = (name.Text.Trim().ToLowerInvariant(), vault.Value.Id, role.Value, Model.ExpiresAt(expiry.Value.Seconds));
            var made = await model.Call(c => c.CreateAgent(a.Id, n, v, r, until));
            key = made.Key;
            form.Visibility = Visibility.Collapsed;
            result.Children.Add(Label("Agent key"));
            result.Children.Add(Card(T(key, 14, mono: true).Also(t => t.IsTextSelectionEnabled = false), 12));
            result.Children.Add(Secondary("Copy", () => model.Copy(key, "Agent key"), icon: Symbol.Copy).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            if (made.Warning is { } w) result.Children.Add(Note(w));
            result.Children.Add(Muted($"This is the only time it's shown. Store it where the agent runs; anyone with it acts as {n}.", 12));
            result.Children.Add(Label("Use it").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            result.Children.Add(Card(T($"$env:PLAINTEXT_SERVER = \"{a.Server}\"\n$env:PLAINTEXT_AGENT_KEY = \"…\"\n$env:API_TOKEN = \"pt://Vault/Item/password\"\nplaintext run -- powershell -File .\\deploy.ps1", 12, mono: true).Also(t => t.IsTextSelectionEnabled = true), 12));
            result.Children.Add(Muted("plaintext run swaps each pt:// reference in the environment for the secret.", 12));
            result.Children.Add(Muted("For an AI assistant, add the MCP server: command plaintext, argument mcp, with the first two variables.", 12));
            result.Visibility = Visibility.Visible;
            d.PrimaryButtonText = "Done";
            d.CloseButtonText = "";
            d.DefaultButton = ContentDialogButton.None; // a stray Enter doesn't close the only view of the key
            model.Reload();
            _ = Load(a.Id);
            return false;
        }, Ready);
        bool Ready() => key != null || (Ffi.ValidUsername(name.Text.Trim().ToLowerInvariant()) && owned.Length > 0);
        // Not while the key shows: it can't be seen again.
        d.Closing += (_, e) => { if (key != null && e.Result != ContentDialogResult.Primary && !model.Locked) e.Cancel = true; };
        void Update() => d.IsPrimaryButtonEnabled = Ready();
        name.TextChanged += (_, _) => Update();
        name.Loaded += (_, _) => name.Focus(FocusState.Programmatic);
        Update();
        await d.ShowAsync();
    }
}
