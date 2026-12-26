using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// The lock screen: Windows Hello right away when it has sessions, the password below as the fallback. It names the
/// account it opens, and "Sign in with your Emergency Kit" adds one after Windows Hello confirms the PC's owner.
/// </summary>
sealed class UnlockScreen : IScreen
{
    readonly Model model;
    readonly Border view = new();
    string password = "", accountId = "";
    string? error;
    bool busy;
    DateTime busySince;
    /// <summary>An unlock waiting for the account's security key, kept across redraws so the key is asked once.</summary>
    KeyStep? keyStep;
    OnboardingScreen? signingIn;
    readonly PasswordBox pw;
    /// <summary>The owner check before "Sign in with your Emergency Kit" is on screen: no unlock prompt over or after it.</summary>
    bool confirming;
    /// <summary>The lock screen on show, which the window coming back to the front prompts for Windows Hello.</summary>
    static UnlockScreen? live;
    static bool watching;

    public UnlockScreen(Model model)
    {
        this.model = model;
        live = this;
        accountId = model.LockedAccounts.FirstOrDefault()?.Id ?? "";
        pw = Password(L("Password"), "", v => { password = v; }, () => _ = Unlock());
        Show();
        view.SizeChanged += (_, e) => { if (e.NewSize.Height < 720 != compact) { compact = !compact; Show(); } };
        pw.Loaded += (_, _) => pw.Focus(FocusState.Programmatic);
        if (!watching)
        {
            watching = true;
            MainWindow.Instance.Activated += (_, e) =>
            {
                if (e.WindowActivationState != WindowActivationState.Deactivated && live is { model.Locked: true } l) l.AutoPrompt();
            };
        }
        AutoPrompt();
    }

    public UIElement View => view;
    public void Refresh() { if (signingIn != null && !model.OwnerChecked) { signingIn = null; } signingIn?.Refresh(); Show(); }
    public bool Shortcut(Windows.System.VirtualKey key, Windows.System.VirtualKeyModifiers mods) => signingIn?.Shortcut(key, mods) ?? false;

    bool CanHello => model.Store.Hello && model.HelloAvailable && model.Store.AnySession();

    /// <summary>Windows Hello as the lock screen comes up or the window comes back to the front, at most every few seconds.</summary>
    public void AutoPrompt()
    {
        if (!CanHello || model.Unlocking || confirming || signingIn != null || DateTime.UtcNow - model.HelloAsked < TimeSpan.FromSeconds(10)) return;
        if (GetForegroundWindow() != MainWindow.Instance.Hwnd) return;
        _ = Hello();
    }

    /// <summary>
    /// The throttle counts from when the prompt closes too: the window comes back to the front as a cancelled prompt goes,
    /// and that mustn't ask again. While it's open, <see cref="Model.Unlocking"/> holds the next one off.
    /// </summary>
    async Task Hello()
    {
        await model.UnlockWithHello();
    }

    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();

    KnownAccount? Target => model.KnownAccount(accountId) ?? model.LockedAccounts.FirstOrDefault();

    async Task Unlock()
    {
        var k = Target;
        password = pw.Password;
        if (k == null || password.Length == 0 || busy) return;
        busy = true;
        busySince = DateTime.UtcNow;
        error = null;
        Show();
        try
        {
            await model.Unlock(k, password);
            password = "";
            pw.Password = "";
        }
        catch (PlaintextException.KeyNeeded) { keyStep = new KeyStep(model, model.FinishUnlock); password = ""; pw.Password = ""; }
        catch (Exception e) { error = Text.Error(e); }
        finally { busy = false; Show(); }
        // A wrong password stays selected in the field, so typing again replaces it.
        if (error != null) { pw.Focus(FocusState.Programmatic); pw.SelectAll(); }
    }

    /// <summary>Under about 720 tall: smaller sizes, so all of it fits at 360×400.</summary>
    bool compact;

    void Show()
    {
        if (signingIn != null) { view.Child = signingIn.View; return; }
        // UI.md "Unlock" → "The look": one calm column a little above the middle, the wordmark large, whose vaults these
        // are, Windows Hello as a round target in the accent color, "or", then the password.
        var col = Col(compact ? 12 : 20);
        col.MaxWidth = 360;
        col.HorizontalAlignment = HorizontalAlignment.Stretch;
        col.VerticalAlignment = VerticalAlignment.Center;
        col.Margin = new Thickness(0, 0, 0, compact ? 16 : 64);
        col.Children.Add(Wordmark(compact ? 34 : 52).Also(w => w.HorizontalAlignment = HorizontalAlignment.Center));
        var target = Target;
        // Whose vaults these are: the account it opens, or every account's name (the picker below names each).
        var names = model.Known.Select(k => k.Username).ToList();
        var whose = model.Known.Count == 1 && target != null ? Lf("{name} on {host}", ("name", target.Username), ("host", target.Host))
            : names.Count > 1 ? Lf("{names} and {name}", ("names", string.Join(", ", names.SkipLast(1))), ("name", names[^1])) : null;
        if (whose != null) col.Children.Add(T(whose, compact ? 14 : 16, P.Muted).Also(t => { t.HorizontalAlignment = HorizontalAlignment.Center; t.TextAlignment = TextAlignment.Center; }));
        if (CanHello)
        {
            var size = compact ? 64 : 88;
            var circle = new Grid { Width = size + 24, Height = size + 24, HorizontalAlignment = HorizontalAlignment.Center };
            // The soft glow, then the target, no box around it.
            circle.Children.Add(new Microsoft.UI.Xaml.Shapes.Ellipse { Fill = P.Accent, Opacity = 0.16 });
            circle.Children.Add(new Microsoft.UI.Xaml.Shapes.Ellipse { Fill = P.Accent, Width = size, Height = size });
            circle.Children.Add(Glyph("\uEB68", size * 0.5, P.AccentFg).Also(g => { g.HorizontalAlignment = HorizontalAlignment.Center; g.VerticalAlignment = VerticalAlignment.Center; }));
            var hello = new Button { Content = circle, HorizontalAlignment = HorizontalAlignment.Center, Padding = new Thickness(0), BorderThickness = new Thickness(0), CornerRadius = new CornerRadius(size) };
            var clear = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent);
            foreach (var k in new[] { "ButtonBackground", "ButtonBackgroundPointerOver", "ButtonBackgroundPressed", "ButtonBackgroundDisabled", "ButtonBorderBrush", "ButtonBorderBrushPointerOver", "ButtonBorderBrushPressed", "ButtonBorderBrushDisabled" })
                hello.Resources[k] = clear;
            hello.PointerEntered += (_, _) => circle.Opacity = 0.9;
            hello.PointerExited += (_, _) => circle.Opacity = 1;
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(hello, L("Unlock with Windows Hello"));
            ToolTipService.SetToolTip(hello, L("Unlock with Windows Hello"));
            hello.Click += (_, _) => _ = Hello();
            if (model.Unlocking) hello.IsHitTestVisible = false;
            col.Children.Add(hello);
            // The status line keeps two lines' height, so nothing moves as it changes.
            var status = model.Unlocking ? (FrameworkElement)Working(L("Waiting for Windows Hello…"), 14) : T(L("Unlock with Windows Hello"), 14, P.Accent);
            status.HorizontalAlignment = HorizontalAlignment.Center;
            col.Children.Add(new Grid { MinHeight = 40, Children = { status } });
            var or = new Grid { ColumnSpacing = 12 };
            or.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            or.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            or.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            or.Children.Add(new Border { Height = 1, Background = P.Line, VerticalAlignment = VerticalAlignment.Center });
            var orText = Muted(L("or"));
            Grid.SetColumn(orText, 1);
            or.Children.Add(orText);
            var right = new Border { Height = 1, Background = P.Line, VerticalAlignment = VerticalAlignment.Center };
            Grid.SetColumn(right, 2);
            or.Children.Add(right);
            col.Children.Add(or);
        }
        if (model.Known.Count > 1)
        {
            var locked = model.LockedAccounts.ToList();
            var pick = new ComboBox { Header = L("Account"), ItemsSource = locked.Select(k => k.Name).ToList(), HorizontalAlignment = HorizontalAlignment.Stretch };
            pick.SelectedIndex = Math.Max(0, locked.FindIndex(k => k.Id == target?.Id));
            pick.SelectionChanged += (_, _) => { if (pick.SelectedIndex >= 0) { accountId = locked[pick.SelectedIndex].Id; Show(); } };
            col.Children.Add(pick);
        }
        if (keyStep != null && model.KeyPage != null) col.Children.Add(keyStep.View.Detach());
        else
        {
            pw.Header = model.Known.Count > 1 ? Lf("Password for {name}", ("name", target?.Username ?? "")) : L("Password");
            pw.IsEnabled = !busy;
            var go = Icon(ForwardSymbol, L("Unlock"), () => _ = Unlock(), P.Accent);
            if (busy) Busy(go, null, busySince);
            go.VerticalAlignment = VerticalAlignment.Bottom;
            col.Children.Add(Spread(pw.Detach(), go));
            if (ErrorNote(error) is { } e) col.Children.Add(e);
        }
        // Small, at the bottom of the window.
        var foot = Col(0);
        foot.HorizontalAlignment = HorizontalAlignment.Center;
        foot.VerticalAlignment = VerticalAlignment.Bottom;
        // Only after Windows Hello confirms the PC's owner: otherwise anyone at the PC could add an account and reach Settings.
        // Not without Windows Hello: signing out of every account there brings back first run.
        if (model.HelloAvailable)
        {
            foot.Children.Add(Link(L("Sign in with your Emergency Kit"), async () =>
            {
                if (confirming) return;
                if (model.KeyPage != null) model.CancelKeyStep();
                confirming = true;
                bool ok;
                try { ok = await model.ConfirmOwner(); }
                finally { confirming = false; model.HelloAsked = DateTime.UtcNow; }
                if (!ok) return;
                signingIn = new OnboardingScreen(model, adding: true, signIn: true, onClose: () => { signingIn = null; model.EndOwnerCheck(); Show(); });
                Show();
            }).Also(l => l.FontSize = 13));
        }
        foot.Children.Add(FeedbackLink(model));
        var g = new Grid { Padding = new Thickness(24, 24, 24, 12), RowSpacing = 12 };
        g.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        // In a Grid, as Ui.Page: straight in the ScrollViewer it sits right of the middle.
        g.Children.Add(new ScrollViewer { Content = new Grid { Children = { col } }, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, VerticalContentAlignment = VerticalAlignment.Center });
        Grid.SetRow(foot, 1);
        g.Children.Add(foot);
        view.Child = g;
    }
}
