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
        pw = Password("Password", "", v => { password = v; }, () => _ = Unlock());
        Show();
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

    void Show()
    {
        if (signingIn != null) { view.Child = signingIn.View; return; }
        var col = Col(20);
        col.MaxWidth = 380;
        col.HorizontalAlignment = HorizontalAlignment.Center;
        col.VerticalAlignment = VerticalAlignment.Center;
        col.Children.Add(Wordmark(36).Also(w => w.HorizontalAlignment = HorizontalAlignment.Center));
        var target = Target;
        // Which account this opens; with several, the picker below names each.
        if (model.Known.Count == 1 && target != null)
            col.Children.Add(T($"{target.Username} on {target.Host}", 16, P.Muted).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center));
        if (CanHello)
        {
            var hello = new Button
            {
                HorizontalAlignment = HorizontalAlignment.Center,
                Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                BorderThickness = new Thickness(0),
                IsEnabled = !model.Unlocking,
                Content = Col(8,
                    model.Unlocking ? new ProgressRing { IsActive = true, Width = 48, Height = 48 } : Glyph("\uEB68", 52, P.Accent).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
                    T("Unlock with Windows Hello", 16, P.Accent).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center)),
            };
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(hello, "Unlock with Windows Hello");
            hello.Click += (_, _) => _ = Hello();
            col.Children.Add(hello);
        }
        if (model.Known.Count > 1)
        {
            var locked = model.LockedAccounts.ToList();
            var pick = new ComboBox { Header = "Account", ItemsSource = locked.Select(k => k.Name).ToList(), HorizontalAlignment = HorizontalAlignment.Stretch };
            pick.SelectedIndex = Math.Max(0, locked.FindIndex(k => k.Id == target?.Id));
            pick.SelectionChanged += (_, _) => { if (pick.SelectedIndex >= 0) { accountId = locked[pick.SelectedIndex].Id; Show(); } };
            col.Children.Add(pick);
        }
        if (keyStep != null && model.KeyPage != null) col.Children.Add(keyStep.View.Detach());
        else
        {
            pw.Header = model.Known.Count > 1 ? $"Password for {target?.Username ?? ""}" : "Password";
            pw.IsEnabled = !busy;
            var go = busy ? (UIElement)new ProgressRing { IsActive = true, Width = 24, Height = 24, Margin = new Thickness(8, 0, 8, 6) }
                : Icon(Symbol.Forward, "Unlock", () => _ = Unlock(), P.Accent);
            ((FrameworkElement)go).VerticalAlignment = VerticalAlignment.Bottom;
            col.Children.Add(Spread(pw.Detach(), go));
            if (ErrorNote(error) is { } e) col.Children.Add(e);
        }
        // Only after Windows Hello confirms the PC's owner: otherwise anyone at the PC could add an account and reach Settings.
        // Not without Windows Hello: signing out of every account there brings back first run.
        if (model.HelloAvailable)
        {
            col.Children.Add(Link("Sign in with your Emergency Kit", async () =>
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
            }).Also(l => l.Margin = new Thickness(0, 24, 0, 0)));
        }
        col.Children.Add(FeedbackLink(model));
        view.Child = new Grid { Children = { col }, Padding = new Thickness(24) };
    }
}
