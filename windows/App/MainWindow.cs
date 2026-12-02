using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.System;
using WinRT.Interop;

namespace Plaintext;

/// <summary>One of the window's screens: first run, the lock screen, or the vaults.</summary>
interface IScreen
{
    UIElement View { get; }
    /// <summary>The model changed: update what's shown, keeping what's being typed.</summary>
    void Refresh();
    /// <summary>A shortcut (Ctrl+F, Ctrl+N…); true when the screen handled it.</summary>
    bool Shortcut(VirtualKey key, VirtualKeyModifiers mods) => false;
}

/// <summary>
/// The only window: Plaintext's own background (UI.md's bg), the banner on top, toasts at the bottom. It swaps the screen as the model
/// moves between first run, locked and unlocked, and locks with Windows (and on minimize when set to lock at once).
/// </summary>
sealed class MainWindow : Window
{
    public static MainWindow Instance = null!;
    public readonly Model Model;
    public IntPtr Hwnd { get; }
    readonly Grid root = new();
    readonly Border host = new();
    readonly InfoBar banner = new() { Severity = InfoBarSeverity.Error, IsClosable = true, Margin = new Thickness(12), MaxWidth = 720, VerticalAlignment = VerticalAlignment.Top };
    readonly ProgressBar progress = new() { IsIndeterminate = true, VerticalAlignment = VerticalAlignment.Top, Visibility = Visibility.Collapsed };
    readonly Border toast = new() { VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(16, 16, 16, 32), CornerRadius = new CornerRadius(12), Visibility = Visibility.Collapsed };
    IScreen? screen;
    long shownToast;
    readonly Native.SubclassProc subclass; // kept alive: Windows calls it for the window's lifetime

    /// <summary>
    /// Where the data lives: PLAINTEXT_HOME moves it (a second profile, a test run); by default it's in the user's local,
    /// unroamed app data.
    /// </summary>
    public static readonly string DataDir = Path.GetFullPath(Environment.GetEnvironmentVariable("PLAINTEXT_HOME") is { Length: > 0 } home ? home
        : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Plaintext"));

    /// <summary>Bring the window to the front, restored if it was minimized (Plaintext started again, say).</summary>
    public void Raise()
    {
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } op) op.Restore();
        Activate();
        Native.SetForegroundWindow(Hwnd);
    }

    public MainWindow()
    {
        Instance = this;
        Title = "Plaintext";
        Hwnd = WindowNative.GetWindowHandle(this);
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "plaintext.ico"));
        AppWindow.Resize(new Windows.Graphics.SizeInt32(1200, 800));
        if (AppWindow.Presenter is OverlappedPresenter op) { op.PreferredMinimumWidth = 360; op.PreferredMinimumHeight = 480; }

        Model = new Model(DataDir, Native.DeviceName, new Dpapi(), new WindowsHello(() => Hwnd, on => Model!.External = on), new WinClipboard());

        root.Children.Add(host);
        root.Children.Add(progress);
        root.Children.Add(banner);
        root.Children.Add(toast);
        Content = root;
        banner.Closed += (_, _) => Model.DismissBanner();
        root.ActualThemeChanged += (_, _) => { Ui.P.Set(root.ActualTheme == ElementTheme.Dark); Render(); };
        Ui.P.Set(root.ActualTheme == ElementTheme.Dark);

        // Any click or key counts as activity for auto-lock; shortcuts go to the screen.
        root.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, _) => Model.Touch()), true);
        root.AddHandler(UIElement.KeyDownEvent, new KeyEventHandler(OnKey), true);

        // "Lock immediately": when another window comes to the front or this one is minimized.
        Activated += (_, e) =>
        {
            if (e.WindowActivationState == WindowActivationState.Deactivated) Model.Backgrounded();
            else Model.Foregrounded();
        };
        // A copied secret isn't left behind for the next app.
        Closed += (_, _) => Model.ClearClipboard();
        AppWindow.Changed += (_, e) => { if (e.DidPresenterChange || e.DidSizeChange) if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized }) Model.Backgrounded(); };
        // Locking Windows (Win+L, the lid, a screen saver with a password) locks Plaintext too.
        subclass = (h, msg, w, l, id, data) =>
        {
            if (msg == Native.WM_WTSSESSION_CHANGE && (int)w == Native.WTS_SESSION_LOCK) DispatcherQueue.TryEnqueue(Model.Lock);
            return Native.DefSubclassProc(h, msg, w, l);
        };
        Native.SetWindowSubclass(Hwnd, subclass, 1, 0);
        Native.WTSRegisterSessionNotification(Hwnd, 0);
        ApplyCapture();

        // Many changes in a row draw once.
        var queued = false;
        Model.Changed += () =>
        {
            if (queued) return;
            queued = true;
            DispatcherQueue.TryEnqueue(() => { queued = false; Render(); });
        };
        Render();
        _ = Init();
        Screenshots.Watch(root);
    }

    async Task Init()
    {
        Model.HelloAvailable = await WindowsHello.Available();
        Render();
        // Windows Hello asks as Plaintext opens; the lock screen couldn't before it knew Hello is there.
        if (screen is UnlockScreen u) u.AutoPrompt();
    }

    /// <summary>Settings → Security's "Hide from screen capture": screenshots, recordings and screen sharing show it black.</summary>
    public void ApplyCapture() => Native.SetWindowDisplayAffinity(Hwnd, Model.Store.HideFromCapture ? Native.WDA_EXCLUDEFROMCAPTURE : Native.WDA_NONE);

    void Render()
    {
        IScreen next = Model.Known.Count == 0 || Model.Onboarding
            ? screen as OnboardingScreen ?? new OnboardingScreen(Model, adding: false, signIn: false, onClose: null)
            : Model.Locked
                ? screen as UnlockScreen ?? new UnlockScreen(Model)
                : screen as HomeScreen ?? new HomeScreen(Model);
        if (next != screen)
        {
            // A lock closes whatever is open over the window too: Large Type, the generator, menus.
            if (next is UnlockScreen && root.XamlRoot != null) ClosePopups();
            screen = next;
            host.Child = next.View;
            host.Background = Ui.P.Bg;
        }
        else next.Refresh();

        progress.Visibility = Model.Running.Count > 0 && !Model.Locked ? Visibility.Visible : Visibility.Collapsed;
        banner.Message = Model.Banner ?? "";
        banner.IsOpen = Model.Banner != null;
        ShowToast(Model.Toast);
    }

    void ClosePopups()
    {
        foreach (var p in VisualTreeHelper.GetOpenPopupsForXamlRoot(root.XamlRoot))
        {
            if (p.Child is ContentDialog d) d.Hide();
            else p.IsOpen = false;
        }
    }

    void ShowToast(Toast? t)
    {
        if (t == null) { toast.Visibility = Visibility.Collapsed; return; }
        if (t.Id == shownToast && toast.Visibility == Visibility.Visible) return;
        shownToast = t.Id;
        var text = Ui.T(t.Message, 14, Ui.P.Bg);
        text.VerticalAlignment = VerticalAlignment.Center;
        var row = Ui.Row(8, text);
        if (t.Undo != null)
        {
            var undo = new Button { Content = Ui.T("Undo", 14, Ui.P.Bg, bold: true), Background = new SolidColorBrush(Colors.Transparent), BorderThickness = new Thickness(0) };
            undo.Click += (_, _) => { t.Undo(); Model.DismissToast(t.Id); };
            row.Children.Add(undo);
        }
        toast.Child = row;
        toast.Background = Ui.P.Fg;
        toast.Padding = new Thickness(16, t.Undo != null ? 4 : 10, t.Undo != null ? 4 : 16, t.Undo != null ? 4 : 10);
        toast.Visibility = Visibility.Visible;
        Microsoft.UI.Xaml.Automation.Peers.FrameworkElementAutomationPeer.FromElement(text)?.RaiseNotificationEvent(
            Microsoft.UI.Xaml.Automation.Peers.AutomationNotificationKind.ActionCompleted, Microsoft.UI.Xaml.Automation.Peers.AutomationNotificationProcessing.ImportantMostRecent, t.Message, "toast");
        _ = Hide(t.Id, t.Undo != null ? 5000 : 2500);
        async Task Hide(long id, int ms) { await Task.Delay(ms); Model.DismissToast(id); }
    }

    void OnKey(object sender, KeyRoutedEventArgs e)
    {
        Model.Touch();
        if (e.Handled) return;
        var mods = VirtualKeyModifiers.None;
        static bool Down(VirtualKey k) => Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(k).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down);
        if (Down(VirtualKey.Control)) mods |= VirtualKeyModifiers.Control;
        if (Down(VirtualKey.Shift)) mods |= VirtualKeyModifiers.Shift;
        if (Down(VirtualKey.Menu)) mods |= VirtualKeyModifiers.Menu;
        if (mods == VirtualKeyModifiers.None && e.Key is not (VirtualKey.Escape or VirtualKey.F5)) return;
        if (screen?.Shortcut(e.Key, mods) == true) e.Handled = true;
    }
}
