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

    public SettingsPage(Model model, HomeScreen home)
    {
        this.model = model;
        this.home = home;
        Build();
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
        + string.Join(",", MainWindow.Instance.Pipe.Clients.Paired.Select(p => p.Id));

    const string PasskeyWork = "passkeys";

    static ComboBox Choice(string header, int value, (int Value, string Name)[] options, Action<int> onChange)
    {
        var c = new ComboBox { Header = header, ItemsSource = options.Select(o => o.Name).ToList(), MinWidth = 220 };
        c.SelectedIndex = Math.Max(0, Array.FindIndex(options, o => o.Value == value));
        c.SelectionChanged += (_, _) => { if (c.SelectedIndex >= 0) onChange(options[c.SelectedIndex].Value); };
        return c;
    }

    static ToggleSwitch Switch(string header, bool on, Action<bool> onChange, bool enabled = true)
    {
        var t = new ToggleSwitch { Header = header, IsOn = on, IsEnabled = enabled };
        t.Toggled += (_, _) => onChange(t.IsOn);
        return t;
    }

    void Build()
    {
        shown = Key();
        if (adding != null) { host.Child = adding.View; return; }
        if (account != null) { host.Child = account.View; return; }
        var col = Col(12, Title("Settings", 26));

        col.Children.Add(Label("Accounts").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        foreach (var k in model.Known)
        {
            var info = model.Account(k.Id);
            var status = info == null ? " · Locked" : info.Pending ? " · Changes waiting to sync" : "";
            var row = Spread(Row(12, Glyph("\uE77B", 18, P.Accent), Col(0, T(k.Username, 15), Muted(k.Host + status, 12))).Also(r => r.VerticalAlignment = VerticalAlignment.Center),
                Glyph("\uE76C", 12, P.Muted).Also(g => g.VerticalAlignment = VerticalAlignment.Center)); // the chevron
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
            open.Click += (_, _) =>
            {
                AccountPage? page = null;
                // A page that's gone (its account signed out, a timer of its own) never closes the one open now.
                page = account = new AccountPage(model, k, () => { if (account == page) { account = null; Build(); } });
                Build();
            };
            col.Children.Add(open);
        }
        col.Children.Add(Secondary("Add account", () =>
        {
            adding = new OnboardingScreen(model, adding: true, signIn: false, onClose: () => { adding = null; Build(); });
            Build();
        }, icon: Symbol.Add).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));

        col.Children.Add(Label("Security").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var s = model.Store;
        col.Children.Add(Choice("Auto-lock", s.AutoLockMinutes,
            [(0, "Immediately"), (1, "After 1 minute"), (5, "After 5 minutes"), (10, "After 10 minutes"), (60, "After 1 hour"), (480, "After 8 hours")],
            v => s.AutoLockMinutes = v));
        col.Children.Add(Switch("Unlock with Windows Hello", s.Hello && model.HelloAvailable, model.HelloChanged,
            enabled: model.HelloAvailable && !model.Running.Contains(Model.HelloWork)));
        col.Children.Add(Choice("Clear copied secrets", s.ClipboardSeconds, [(30, "After 30 seconds"), (90, "After 90 seconds"), (300, "After 5 minutes")], v => s.ClipboardSeconds = v));
        col.Children.Add(Switch("Hide from screenshots and screen sharing", s.HideFromCapture, on => { try { s.HideFromCapture = on; } finally { MainWindow.Instance.ApplyCapture(); } }));
        if (Passkeys.Supported)
        {
            col.Children.Add(Switch("Save and use passkeys with Plaintext", Passkeys.State != null,
                on => model.Act(PasskeyWork, on ? Passkeys.TurnOn : Passkeys.TurnOff), enabled: !model.Running.Contains(PasskeyWork)));
            if (Passkeys.State == false)
                col.Children.Add(Col(0, Muted("To finish, turn on Plaintext in Windows Settings under Accounts, Passkeys, Advanced options.", 12),
                    new HyperlinkButton { Content = "Open Windows Settings", Padding = new Thickness(0, 4, 0, 4) }.Also(b => b.Click += (_, _) => _ = Passkeys.OpenWindowsSettings())));
            else if (Passkeys.State == true)
                col.Children.Add(Muted("Edge, Chrome and other apps save new passkeys to your vaults and sign in with them.", 12));
        }
        col.Children.Add(Muted(
            "Plaintext also locks when Windows locks and when the PC sleeps or hibernates. Copied passwords and codes stay out of clipboard history and aren't synced to your other devices." +
            (model.HelloAvailable ? "" : " Set up Windows Hello (a face, a fingerprint or a PIN) in Windows Settings to unlock with it."), 12));

        col.Children.Add(Label("Quick Access").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var keys = Tray.Shortcuts.Select(k => k.Name).Append("Off").ToArray();
        col.Children.Add(Choice("Shortcut", Math.Max(0, Array.IndexOf(keys, s.QuickAccessKey)), [.. keys.Select((k, i) => (i, k == "Off" ? "None" : k))], v =>
        {
            s.QuickAccessKey = keys[v];
            MainWindow.Instance.BindHotkey();
            Build();
        }));
        col.Children.Add(Muted(
            (s.QuickAccessKey == "Off" ? "Open Quick Access from Plaintext's icon in the notification area."
                : MainWindow.Instance.HotkeyTaken ? $"Another app already uses {s.QuickAccessKey}, so pick another shortcut or open Quick Access from Plaintext's icon in the notification area."
                : $"Press {s.QuickAccessKey} in any app to open Quick Access.") +
            " It searches your items above the app you're in. Enter types a login's username and password into that app, Ctrl+Enter its one-time code, and Ctrl+C copies the password.", 12));
        col.Children.Add(Switch("Keep Plaintext in the notification area when its window closes", s.KeepInTray, on => s.KeepInTray = on));

        col.Children.Add(Label("Browsers and the CLI").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(Muted("The Plaintext extension in Chrome, Edge or Firefox can fill from your vaults through this app, and the plaintext CLI can unlock through it. Pair the extension in its settings, or run plaintext pair. Plaintext asks you each time one of them unlocks.", 12));
        var clients = MainWindow.Instance.Pipe.Clients;
        foreach (var p in clients.Paired)
            col.Children.Add(Spread(Col(0, T(p.Name, 15), Muted("Paired " + Text.Day((ulong)p.Added), 12)).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
                Secondary("Remove", () => clients.Remove(p.Id)).Also(b => AutomationProperties.SetName(b, "Remove " + p.Name))));

        col.Children.Add(Label("Items").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(Switch("Sort by recently changed", s.SortRecent, on => { s.SortRecent = on; model.Reload(); }));

        col.Children.Add(Label("Import and export").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(Muted("Bring your items over from 1Password, Bitwarden, a browser or a Credential Exchange file, or save them as a file another password manager can import.", 12));
        col.Children.Add(Row(8,
            Secondary("Import…", () => Dialogs.Run(model, () => Dialogs.Import(model, host.XamlRoot))).Also(b => b.MinWidth = 120),
            Secondary("Export…", () => Dialogs.Run(model, () => Dialogs.Export(model, host.XamlRoot))).Also(b => b.MinWidth = 120)));
        col.Children.Add(Label("Share links").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var defaultPage = Ffi.DefaultLinkPage();
        col.Children.Add(Field("Link page", s.LinkPage.Length == 0 ? defaultPage : s.LinkPage, v => s.LinkPage = v.Trim() == defaultPage ? "" : v.Trim(), mono: true));
        col.Children.Add(Muted("The page that opens shared links. If you host your own copy, put its address here; never host it on your vault server.", 12));

        col.Children.Add(Label("About").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var version = typeof(SettingsPage).Assembly.GetName().Version;
        col.Children.Add(Spread(T("Version"), Muted($"{version?.Major}.{version?.Minor}.{version?.Build}")));
        col.Children.Add(Row(16,
            Link("Send feedback…", () => Feedback.Send(model)),
            new HyperlinkButton { Content = "Source code", NavigateUri = new Uri("https://github.com/backmeupplz/plaintext") },
            new HyperlinkButton { Content = "getplaintext.org", NavigateUri = new Uri("https://getplaintext.org") }));
        col.Children.Add(Muted("Plaintext uses post-quantum cryptography: vault keys are sealed with ML-KEM-768 + X25519, signatures use ML-DSA-65 + Ed25519, and HTTPS offers X25519MLKEM768. Your vaults are encrypted on your devices, and Plaintext Cloud or your own server keeps them only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server does see usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.", 12));
        col.Children.Add(Primary("Lock now", model.Lock).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; b.Margin = new Thickness(0, 12, 0, 24); }));
        AutomationProperties.SetName(col, "Settings");
        host.Child = Ui.Page(col, 640);
    }
}
