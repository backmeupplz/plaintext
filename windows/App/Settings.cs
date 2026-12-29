using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>Settings: accounts (each opens its own page; add one), security, Quick Access, the list's order, about.</summary>
sealed class SettingsPage
{
    readonly Model model;
    readonly HomeScreen home;
    readonly Border host = new();
    OnboardingScreen? adding;
    AccountPage? account;

    /// <param name="on">The account it opens on (its page, or its People).</param>
    public SettingsPage(Model model, HomeScreen home, HomeScreen.AccountRow? on = null)
    {
        this.model = model;
        this.home = home;
        if (on != null && model.KnownAccount(on.Account) is { } k) Open(k, on.Part == HomeScreen.AccountPart.People);
        else Build();
    }

    /// <summary>The sidebar row of the account page (or its People) shown, or null.</summary>
    public HomeScreen.AccountRow? At => account == null ? null : new(account.Id, account.OnPeople ? HomeScreen.AccountPart.People : HomeScreen.AccountPart.Settings);

    void Open(KnownAccount k, bool people = false)
    {
        AccountPage? page = null;
        // A page that's gone (its account signed out, a timer of its own) never closes the one open now.
        page = account = new AccountPage(model, k, () => { if (account == page) { account = null; Build(); home.SelectSidebar(); } }, home.SelectSidebar, people);
        Build();
        home.SelectSidebar();
    }

    public UIElement View => host;

    string shown = "";

    /// <summary>Drawn again only when what it shows changed, so a sync doesn't close an open menu.</summary>
    public void Refresh()
    {
        var now = Key();
        if (adding != null) adding.Refresh();
        else if (account != null) account.Refresh();
        else if (now != shown) Build();
    }

    string Key() => string.Join("|", model.Known.Select(k => k.Name + (model.Account(k.Id)?.Pending ?? null))) + model.HelloAvailable + model.Store.Hello + model.Running.Contains(Model.HelloWork) + Passkeys.State + model.Running.Contains(PasskeyWork)
        + string.Join(",", MainWindow.Instance.Pipe.Clients.Paired.Select(p => p.Id)) + (Startup.On, Startup.Fixed, Startup.OffInWindows, model.Running.Contains(StartupWork)) + MainWindow.Instance.Ssh.Taken + MainWindow.Instance.Updater.Version;

    const string PasskeyWork = "passkeys", StartupWork = "startup";

    /// <summary>Each server's version, asked once per page: absent until asked, null while asking.</summary>
    readonly Dictionary<string, string?> versions = [];
    /// <summary>What shows each server's version on the page as last drawn.</summary>
    readonly Dictionary<string, Action> showVersion = [];

    /// <summary>About's line for each server: its version, with its host when there are several.</summary>
    void ServerVersions(StackPanel col)
    {
        var servers = model.Known.Select(k => k.Server).Distinct().ToList();
        foreach (var server in servers)
        {
            var line = Muted("", 13);
            void Show()
            {
                var v = versions.GetValueOrDefault(server) ?? L("Checking…");
                line.Text = servers.Count > 1 ? Lf("Server {host}: {version}", ("host", Text.Host(server)), ("version", v)) : Lf("Server version: {version}", ("version", v));
            }
            Show();
            showVersion[server] = Show;
            col.Children.Add(line);
            if (versions.TryAdd(server, null)) _ = Ask(server);
        }

        async Task Ask(string server)
        {
            string v;
            try { v = string.Concat((await model.Call(_ => Ffi.ServerInfo(server))).Version.Take(40)); }
            catch (Exception) { v = L("Not reachable"); }
            versions[server] = v;
            if (showVersion.TryGetValue(server, out var show)) show();
        }
    }

    static ComboBox Choice(string header, int value, (int Value, string Name)[] options, Action<int> onChange)
    {
        var c = new ComboBox { Header = header, ItemsSource = options.Select(o => o.Name).ToList(), MinWidth = 220 };
        c.SelectedIndex = Math.Max(0, Array.FindIndex(options, o => o.Value == value));
        c.SelectionChanged += (_, _) => { if (c.SelectedIndex >= 0) onChange(options[c.SelectedIndex].Value); };
        return c;
    }

    static ToggleSwitch Switch(string header, bool on, Action<bool> onChange, bool enabled = true)
    {
        var t = new ToggleSwitch { Header = header, IsOn = on, IsEnabled = enabled, OnContent = L("On"), OffContent = L("Off") };
        t.Toggled += (_, _) => onChange(t.IsOn);
        return t;
    }

    void Build()
    {
        shown = Key();
        if (adding != null) { host.Child = adding.View; return; }
        if (account != null) { host.Child = account.View; return; }
        var col = Col(12, Title(L("Settings"), 26));

        col.Children.Add(Label(L("Accounts")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        foreach (var k in model.Known)
        {
            var info = model.Account(k.Id);
            var status = info == null ? " · " + L("Locked") : info.Pending ? " · " + L("Changes waiting to sync") : "";
            var row = Spread(Row(12, Glyph("\uE77B", 18, P.Accent), Col(0, T(k.Username, 15), Muted(k.Host + status, 12))).Also(r => r.VerticalAlignment = VerticalAlignment.Center),
                Glyph(Chevron, 12, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center)); // the chevron
            var open = new Button
            {
                Content = row,
                HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Background = P.Surface,
                BorderBrush = P.Line,
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(12, 10, 12, 10),
            };
            AutomationProperties.SetName(open, k.Name + status);
            open.Click += (_, _) => Open(k);
            col.Children.Add(open);
        }
        col.Children.Add(Secondary(L("Add account"), () =>
        {
            adding = new OnboardingScreen(model, adding: true, signIn: false, onClose: () => { adding = null; Build(); });
            Build();
        }, icon: Symbol.Add).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));

        col.Children.Add(Label(L("Security")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var s = model.Store;
        col.Children.Add(Choice(L("Auto-lock"), s.AutoLockMinutes,
            [(0, L("Immediately")), (1, L("After 1 minute")), (5, L("After 5 minutes")), (10, L("After 10 minutes")), (60, L("After 1 hour")), (480, L("After 8 hours")), (-1, L("When this device locks"))],
            v => s.AutoLockMinutes = v));
        col.Children.Add(Switch(L("Unlock with Windows Hello"), s.Hello && model.HelloAvailable, model.HelloChanged,
            enabled: model.HelloAvailable && !model.Running.Contains(Model.HelloWork)));
        col.Children.Add(Choice(L("Clear copied secrets"), s.ClipboardSeconds, [(30, L("After 30 seconds")), (90, L("After 90 seconds")), (300, L("After 5 minutes"))], v => s.ClipboardSeconds = v));
        col.Children.Add(Switch(L("Minimize after copying"), s.MinimizeAfterCopy, on => s.MinimizeAfterCopy = on));
        col.Children.Add(Muted(L("After you use a copy button, Plaintext minimizes, so you can paste right away. Pressing the field itself only copies."), 12));
        col.Children.Add(Switch(L("Return to the browser after unlocking"), s.StepAside, on => s.StepAside = on));
        col.Children.Add(Muted(L("When you unlock Plaintext for the browser extension, its window goes out of the way by itself."), 12));
        col.Children.Add(Link(L("Generator history"), () => Dialogs.Run(model, () => GeneratorDialog.History(host.XamlRoot, model))).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left));
        col.Children.Add(Switch(L("Hide from screenshots and screen sharing"), s.HideFromCapture, on => { try { s.HideFromCapture = on; } finally { MainWindow.Instance.ApplyCapture(); } }));
        ToggleSwitch pickedPasskeys = null!;
        if (Passkeys.Supported)
        {
            col.Children.Add(Switch(L("Save and use passkeys with Plaintext"), Passkeys.State != null,
                on => model.Act(PasskeyWork, on ? Passkeys.TurnOn : Passkeys.TurnOff), enabled: !model.Running.Contains(PasskeyWork)));
            if (Passkeys.State == false)
                col.Children.Add(Col(0, Muted(L("To finish, turn on Plaintext in Windows Settings under Accounts, Passkeys, Advanced options."), 12),
                    new HyperlinkButton { Content = L("Open Windows Settings"), Padding = new Thickness(0, 4, 0, 4) }.Also(b => b.Click += (_, _) => _ = Passkeys.OpenWindowsSettings())));
            else if (Passkeys.State == true)
                col.Children.Add(Muted(L("Edge, Chrome and other apps save new passkeys to your vaults and sign in with them."), 12));
        }
        // Windows takes only installed packages as passkey managers, so for the portable zip the browser extension asks.
        else if (!Native.StoreBuild)
        {
            col.Children.Add(Switch(L("Save and use passkeys with Plaintext"), s.BrowserPasskeys, on => { s.BrowserPasskeys = on; pickedPasskeys.IsEnabled = on; }));
            col.Children.Add(Muted(L("Works in the browsers paired with this app. Plaintext asks you each time."), 12));
        }
        col.Children.Add(Muted(
            L("Plaintext also locks when Windows locks and when the PC sleeps or hibernates. Copied passwords and codes stay out of clipboard history and aren't synced to your other devices.") +
            (model.HelloAvailable ? "" : " " + L("Set up Windows Hello (a face, a fingerprint or a PIN) in Windows Settings to unlock with it.")), 12));

        col.Children.Add(Label(L("Quick Access")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var keys = Tray.Shortcuts.Select(k => k.Name).Append("Off").ToArray();
        col.Children.Add(Choice(L("Shortcut"), Math.Max(0, Array.IndexOf(keys, s.QuickAccessKey)), [.. keys.Select((k, i) => (i, k == "Off" ? L("None") : k))], v =>
        {
            s.QuickAccessKey = keys[v];
            MainWindow.Instance.BindHotkey();
            Build();
        }));
        col.Children.Add(Muted(
            (s.QuickAccessKey == "Off" ? L("Open Quick Access from Plaintext's icon in the notification area.")
                : MainWindow.Instance.HotkeyTaken ? Lf("Another app already uses {keys}, so pick another shortcut or open Quick Access from Plaintext's icon in the notification area.", ("keys", s.QuickAccessKey))
                : Lf("Press {keys} in any app to open Quick Access.", ("keys", s.QuickAccessKey))) +
            " " + L("It searches your items above the app you're in. Enter types a login's username and password into that app, Ctrl+Enter its one-time code, and Ctrl+C copies the password."), 12));
        ToggleSwitch lockOnClose = null!;
        col.Children.Add(Switch(L("Keep Plaintext in the notification area when its window closes"), s.KeepInTray, on => { s.KeepInTray = on; lockOnClose.IsEnabled = on; }));
        // It means nothing when closing quits, so it follows the switch above.
        col.Children.Add(lockOnClose = Switch(L("Lock when the window closes"), s.LockOnClose, on => s.LockOnClose = on, enabled: s.KeepInTray));
        col.Children.Add(Muted(Native.StoreBuild ? L("Off, Plaintext stays unlocked in the notification area until the idle time or Windows locks.")
            : L("Off, Plaintext stays unlocked in the notification area until the idle time or Windows locks, so your browser keeps filling."), 12));

        col.Children.Add(Switch(L("Start at login"), Startup.On, on => model.Act(StartupWork, () => Startup.Set(on)),
            enabled: !Startup.Fixed && !Startup.OffInWindows && !model.Running.Contains(StartupWork)));
        col.Children.Add(Muted(L("Plaintext starts in the tray, locked, with no window."), 12));
        if (Startup.OffInWindows)
            col.Children.Add(new HyperlinkButton { Content = L("Open Windows Settings"), Padding = new Thickness(0, 4, 0, 4), NavigateUri = new Uri("ms-settings:startupapps") });

        col.Children.Add(Label(L("Browsers and the CLI")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        if (Native.StoreBuild)
        {
            col.Children.Add(Muted(L("Plaintext from the Microsoft Store doesn't connect to the browser extension. The extension works on its own: sign in there with the same account."), 12));
            col.Children.Add(Muted(L("The plaintext CLI can unlock through this app: run plaintext pair. Plaintext asks you each time it unlocks."), 12));
        }
        else col.Children.Add(Muted(L("The Plaintext extension in Chrome, Edge or Firefox can fill from your vaults through this app, and the plaintext CLI can unlock through it. Pair the extension in its settings, or run plaintext pair. Plaintext asks you each time one of them unlocks."), 12));
        var clients = MainWindow.Instance.Pipe.Clients;
        foreach (var p in clients.Paired)
            col.Children.Add(Spread(Col(0, T(p.Name, 15), Muted(Lf("Paired {date}", ("date", Text.Day((ulong)p.Added))), 12)).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
                Secondary(L("Remove"), () => clients.Remove(p.Id)).Also(b => AutomationProperties.SetName(b, Lf("Remove {name}", ("name", p.Name))))));

        if (!Passkeys.Supported && !Native.StoreBuild)
        {
            // It means nothing while Plaintext doesn't answer passkeys, so it follows that switch.
            col.Children.Add(pickedPasskeys = Switch(L("Don’t ask again for a passkey picked in the browser"), s.TrustsPickedPasskeys, on => s.TrustsPickedPasskeys = on, enabled: s.BrowserPasskeys));
            col.Children.Add(Muted(L("While Plaintext is unlocked, picking a passkey in its list on a page signs you in at once. Whoever took over your browser could then use your passkeys too."), 12));
            col.Children.Add(Muted(L("In Firefox and browsers built on it, Plaintext still asks: they can’t tell whether a page covers the list."), 12));
        }

        MainWindow.Instance.Ssh.Settings(col, Build);

        col.Children.Add(Label(L("Items")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(Switch(L("Sort by recently changed"), s.SortRecent, on => { s.SortRecent = on; model.Reload(); }));
        col.Children.Add(Switch(L("New logins fill only on their subdomain"), s.NewExact, on => { s.NewExact = on; Ffi.SetNewLoginsExact(on); }));
        col.Children.Add(Muted(L("You can change it for each login. Logins you already have stay as they are."), 12));
        col.Children.Add(Switch(L("Website icons"), s.SiteIcons, model.SetSiteIcons));
        col.Children.Add(Muted(L("Get each site's icon from the site. Those sites, and your network, can see which ones you have accounts with."), 12));

        col.Children.Add(Label(L("Import and export")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(Muted(L("Bring your items over from 1Password, Bitwarden, a browser or a Credential Exchange file, or save them as a file another password manager can import."), 12));
        col.Children.Add(Row(8,
            Secondary(L("Import…"), () => Dialogs.Run(model, () => Dialogs.Import(model, host.XamlRoot))).Also(b => b.MinWidth = 120),
            Secondary(L("Export…"), () => Dialogs.Run(model, () => Dialogs.Export(model, host.XamlRoot))).Also(b => b.MinWidth = 120)));
        col.Children.Add(Label(L("Share links")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var defaultPage = Ffi.DefaultLinkPage();
        col.Children.Add(Field(L("Link page"), s.LinkPage.Length == 0 ? defaultPage : s.LinkPage, v => s.LinkPage = v.Trim() == defaultPage ? "" : v.Trim(), mono: true));
        col.Children.Add(Muted(L("The page that opens shared links. If you host your own copy, put its address here; never host it on your vault server."), 12));

        col.Children.Add(Label(L("Language")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var language = new ComboBox { ItemsSource = new[] { L("Same as this device") }.Concat(L10n.Languages.Select(l => l.Name)).ToList(), MinWidth = 220 };
        language.SelectedIndex = Array.FindIndex(L10n.Languages, l => l.Code == s.Language) + 1;
        language.SelectionChanged += (_, _) => { if (language.SelectedIndex >= 0) s.Language = language.SelectedIndex == 0 ? "" : L10n.Languages[language.SelectedIndex - 1].Code; };
        AutomationProperties.SetName(language, L("Language"));
        col.Children.Add(language);
        col.Children.Add(Muted(L("Plaintext speaks it the next time it opens."), 12));

        col.Children.Add(Label(L("About")).Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var version = typeof(SettingsPage).Assembly.GetName().Version;
        col.Children.Add(Spread(T(L("Version")), Muted($"{version?.Major}.{version?.Minor}.{version?.Build}")));
        ServerVersions(col);
        if (Updater.Supported)
        {
            col.Children.Add(Switch(L("Check for new versions"), s.LookForUpdates, on => { s.LookForUpdates = on; if (on) _ = MainWindow.Instance.Updater.Look(); }));
            col.Children.Add(Muted(Updater.Installs ? L("Plaintext asks GitHub for its latest version. Scoop downloads it, and it's installed when you restart Plaintext.") : L("Plaintext asks GitHub for its latest version and tells you when there's a new one."), 12));
            if (MainWindow.Instance.Updater.Version is { } newer)
                col.Children.Add(Spread(T(Lf("Plaintext {version} is ready", ("version", newer))).Also(t => t.VerticalAlignment = Microsoft.UI.Xaml.VerticalAlignment.Center), Secondary(Updater.Action, MainWindow.Instance.Updater.Act)));
        }
        col.Children.Add(Wrap(16,
            Link(L("Send feedback…"), () => Feedback.Send(model)),
            new HyperlinkButton { Content = L("Source code"), NavigateUri = new Uri("https://github.com/backmeupplz/plaintext") },
            new HyperlinkButton { Content = "getplaintext.org", NavigateUri = new Uri("https://getplaintext.org") }));
        col.Children.Add(Muted(L("Plaintext uses post-quantum cryptography: vault keys are sealed with ML-KEM-768 + X25519, signatures use ML-DSA-65 + Ed25519, and HTTPS offers X25519MLKEM768. Your vaults are encrypted on your devices, and Plaintext Cloud or your own server keeps them only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server does see usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing."), 12));
        col.Children.Add(Primary(L("Lock now"), model.Lock).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; b.Margin = new Thickness(0, 12, 0, 24); }));
        AutomationProperties.SetName(col, L("Settings"));

        host.Child = Ui.Page(col, 640);
    }
}
