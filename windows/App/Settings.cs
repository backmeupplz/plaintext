using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>Settings: accounts (Emergency Kit, sign out, add one), security, the list's order, about.</summary>
sealed class SettingsPage
{
    readonly Model model;
    readonly HomeScreen home;
    readonly Border host = new();
    OnboardingScreen? adding;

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
        var now = string.Join("|", model.Known.Select(k => k.Name + (model.Account(k.Id)?.Pending ?? null))) + model.HelloAvailable + model.Store.Hello + model.Running.Contains(Model.HelloWork);
        if (adding != null) adding.Refresh();
        else if (now != shown) Build();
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
        var t = new ToggleSwitch { Header = header, IsOn = on, IsEnabled = enabled };
        t.Toggled += (_, _) => onChange(t.IsOn);
        return t;
    }

    void Build()
    {
        shown = string.Join("|", model.Known.Select(k => k.Name + (model.Account(k.Id)?.Pending ?? null))) + model.HelloAvailable + model.Store.Hello + model.Running.Contains(Model.HelloWork);
        if (adding != null) { host.Child = adding.View; return; }
        var col = Col(12, Title("Settings", 26));

        col.Children.Add(Label("Accounts").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        foreach (var k in model.Known)
        {
            var info = model.Account(k.Id);
            var status = info == null ? " · Locked" : info.Pending ? " · Changes waiting to sync" : "";
            var sk = model.Store.SecretKey(k.Id);
            var kitMenu = new MenuFlyout();
            var savePdf = new MenuFlyoutItem { Text = "Save Emergency Kit as PDF", IsEnabled = sk != null };
            savePdf.Click += (_, _) => _ = OnboardingScreen.SaveKitFile(model, sk!, k.Server, k.Username);
            var copyText = new MenuFlyoutItem { Text = "Copy Emergency Kit as text", IsEnabled = sk != null };
            copyText.Click += (_, _) => model.Copy(Kit.AsText(sk!, k.Server, k.Username), "Emergency Kit");
            var signOut = new MenuFlyoutItem { Text = "Sign out of this account", Foreground = P.Danger };
            signOut.Click += async (_, _) =>
            {
                if (await Confirm(host.XamlRoot, $"Sign out of {k.Name}?", "This PC forgets the account and its Secret Key. To use it here again, sign in with its Emergency Kit.", "Sign out"))
                    model.Act("signout/" + k.Id, () => model.SignOut(k.Id));
            };
            kitMenu.Items.Add(savePdf);
            kitMenu.Items.Add(copyText);
            kitMenu.Items.Add(new MenuFlyoutSeparator());
            kitMenu.Items.Add(signOut);
            var more = Icon(Symbol.More, $"{k.Username}: more", () => { });
            more.Flyout = kitMenu;
            var row = Spread(Row(12, Glyph("\uE77B", 18, P.Accent), Col(0, T(k.Username, 15), Muted(k.Host + status, 12))).Also(r => r.VerticalAlignment = VerticalAlignment.Center), more);
            col.Children.Add(Card(row, 10));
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
        col.Children.Add(Muted(
            "Plaintext also locks when Windows locks. Copied passwords and codes stay out of clipboard history and aren't synced to your other devices." +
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
            " It searches your items above the app you're in. Enter types a login's username and password into that app, and Ctrl+C copies the password.", 12));
        col.Children.Add(Switch("Keep Plaintext in the notification area when its window closes", s.KeepInTray, on => s.KeepInTray = on));

        col.Children.Add(Label("Items").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(Switch("Sort by recently changed", s.SortRecent, on => { s.SortRecent = on; model.Reload(); }));

        col.Children.Add(Label("About").Also(l => l.Margin = new Thickness(0, 16, 0, 0)));
        var version = typeof(SettingsPage).Assembly.GetName().Version;
        col.Children.Add(Spread(T("Version"), Muted($"{version?.Major}.{version?.Minor}.{version?.Build}")));
        col.Children.Add(Row(16,
            new HyperlinkButton { Content = "Source code", NavigateUri = new Uri("https://github.com/backmeupplz/plaintext") },
            new HyperlinkButton { Content = "getplaintext.org", NavigateUri = new Uri("https://getplaintext.org") }));
        col.Children.Add(Muted("Plaintext uses post-quantum cryptography: vault keys are sealed with ML-KEM-768 + X25519, signatures use ML-DSA-65 + Ed25519, and HTTPS offers X25519MLKEM768. Your vaults are encrypted on your devices, and Plaintext Cloud or your own server keeps them only as ciphertext, so nobody who breaks in can read them or crack your password offline. The server does see usernames, device names, IP addresses, who shares which vault, item counts, sizes and timing.", 12));
        col.Children.Add(Primary("Lock now", model.Lock).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; b.Margin = new Thickness(0, 12, 0, 24); }));
        AutomationProperties.SetName(col, "Settings");
        host.Child = Ui.Page(col, 640);
    }
}
