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
    readonly Tray? tray;
    readonly TaskbarBadge badge;
    QuickAccessWindow? quick;
    bool quitting;
    /// <summary>The browser extension's host and the CLI reach the app here.</summary>
    public readonly ClientPipe Pipe;

    /// <summary>
    /// Where the data lives: PLAINTEXT_HOME moves it (a second profile, a test run); by default it's in the user's local,
    /// unroamed app data.
    /// </summary>
    public static readonly string DataDir = Path.GetFullPath(Environment.GetEnvironmentVariable("PLAINTEXT_HOME") is { Length: > 0 } home ? home
        : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Plaintext"));

    /// <summary>Bring the window to the front, restored if it was minimized (Plaintext started again, say).</summary>
    public void Raise()
    {
        AppWindow.Show(); // closed to the notification area
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } op) op.Restore();
        Activate();
        Native.SetForegroundWindow(Hwnd);
    }

    public MainWindow()
    {
        Instance = this;
        Title = "Plaintext";
        Hwnd = WindowNative.GetWindowHandle(this);
        badge = new TaskbarBadge(Hwnd);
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

        // "Lock immediately": when another app's window comes to the front (Quick Access opening isn't one) or this one
        // is minimized.
        Activated += (_, e) =>
        {
            if (e.WindowActivationState == WindowActivationState.Deactivated) DispatcherQueue.TryEnqueue(() => { if (!Native.OursInFront()) Model.Backgrounded(); });
            else Model.Foregrounded();
        };
        // Closing leaves Plaintext, locked, in the notification area (Settings → Quick Access), unless it's quitting.
        AppWindow.Closing += (_, e) =>
        {
            if (quitting || !Model.Store.KeepInTray || tray?.Shown != true) return;
            e.Cancel = true;
            quick?.Hide();
            AppWindow.Hide();
            Away?.Invoke();
            Model.Lock(); // as quitting did: closing still ends the session, and Quick Access asks Windows Hello
        };
        // A copied secret isn't left behind for the next app. Quick Access, hidden, would keep the app running.
        Closed += (_, _) =>
        {
            Model.ClearClipboard();
            Model.WipeOpened();
            tray?.Dispose();
            Application.Current.Exit();
        };
        AppWindow.Changed += (_, e) =>
        {
            if ((e.DidPresenterChange || e.DidSizeChange) && AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized })
            {
                Away?.Invoke();
                Model.Backgrounded();
            }
        };
        // Locking Windows (Win+L, the lid, a screen saver with a password) locks Plaintext too, and so does sleep or
        // hibernation, which needn't lock Windows: that one at once, here on the UI thread, before memory goes to disk
        // or the PC stops (a queued lock could run only after it wakes).
        subclass = (h, msg, w, l, id, data) =>
        {
            if (msg == Native.WM_WTSSESSION_CHANGE && (int)w == Native.WTS_SESSION_LOCK) DispatcherQueue.TryEnqueue(() => { quick?.Hide(); Away?.Invoke(); Model.Lock(); });
            else if (msg == Native.WM_POWERBROADCAST && (int)w == Native.PBT_APMSUSPEND)
            {
                // Hiding and the camera mayn't stop the lock; a lock that fails ends the process instead (fails closed).
                try { quick?.Hide(); Away?.Invoke(); } catch (Exception) { }
                try { Model.Lock(); } catch (Exception) { Environment.FailFast("Plaintext couldn't lock before sleep."); }
                // The decrypted screen goes now too, not when the queued redraw runs after waking.
                try { Render(); } catch (Exception) { }
            }
            else if (msg == TaskbarBadge.ButtonCreated) DispatcherQueue.TryEnqueue(badge.Recreated);
            // Signing out of Windows or shutting down may end the process before Closed runs: nothing decrypted stays.
            if (msg == Native.WM_ENDSESSION && w != IntPtr.Zero) { Model.ClearClipboard(); Model.WipeOpened(); }
            return Native.DefSubclassProc(h, msg, w, l);
        };
        Native.SetWindowSubclass(Hwnd, subclass, 1, 0);
        badge.Listen();
        Native.WTSRegisterSessionNotification(Hwnd, 0);
        Native.RegisterSuspendResumeNotification(Hwnd, 0);
        tray = new Tray(this);
        ApplyCapture();
        Pipe = ClientPipe.Start(this);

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
        Screenshots.Watch(root, "shot.txt");
    }

    /// <summary>The window went out of sight: hidden in the notification area, minimized, or Windows locked. The camera stops.</summary>
    public event Action? Away;

    /// <summary>Hidden in the notification area or minimized.</summary>
    public bool OutOfSight => !AppWindow.IsVisible || AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized };

    /// <summary>Another app holds the chosen shortcut, so Quick Access opens only from the notification-area icon.</summary>
    public bool HotkeyTaken => tray?.HotkeyTaken ?? true;

    /// <summary>Settings → Quick Access chose another shortcut (or none).</summary>
    public void BindHotkey() => tray?.Bind();

    /// <summary>Quick Access over <paramref name="front"/>, the app in front when its shortcut was pressed or before the notification-area icon was clicked.</summary>
    public void ShowQuickAccess(IntPtr front) => (quick ??= new QuickAccessWindow(Model, this)).Show(front);

    /// <summary>Quick Access's "Open in Plaintext".</summary>
    public void OpenItem(ItemRef r)
    {
        Raise();
        if (screen is HomeScreen h) h.Open(r);
    }

    /// <summary>The icon's "Quit Plaintext": closes for real, whatever closing the window is set to do.</summary>
    public void Quit()
    {
        quitting = true;
        Close();
    }

    /// <summary>Something to tell the person while no Plaintext window may be showing: a Windows notification from the icon.</summary>
    public void Notify(string text)
    {
        if (tray != null) tray.Notify(text);
        else Model.Say(text);
    }

    async Task Init()
    {
        Model.HelloAvailable = await WindowsHello.Available() && !Screenshots.NoHello;
        Render();
        // Windows Hello asks as Plaintext opens; the lock screen couldn't before it knew Hello is there.
        if (screen is UnlockScreen u) u.AutoPrompt();
    }

    /// <summary>Settings → Security's "Hide from screen capture": screenshots, recordings and screen sharing show it black.</summary>
    public void ApplyCapture()
    {
        Native.SetWindowDisplayAffinity(Hwnd, Model.Store.HideFromCapture ? Native.WDA_EXCLUDEFROMCAPTURE : Native.WDA_NONE);
        quick?.ApplyCapture();
    }

    void Render()
    {
        IScreen next = Model.Known.Count == 0 || Model.Onboarding
            ? screen as OnboardingScreen ?? new OnboardingScreen(Model, adding: false, signIn: false, onClose: null)
            : Model.Locked
                ? screen as UnlockScreen ?? new UnlockScreen(Model)
                : screen as HomeScreen ?? new HomeScreen(Model);
        if (next != screen)
        {
            screen = next;
            host.Child = next.View;
            host.Background = Ui.P.Bg;
            // A lock closes whatever is open over the window too: Large Type, the generator, menus (after the swap, so
            // a popup that fails to close leaves no decrypted screen behind it).
            if (next is UnlockScreen && root.XamlRoot != null) ClosePopups();
        }
        else next.Refresh();

        progress.Visibility = Model.Running.Count > 0 && !Model.Locked ? Visibility.Visible : Visibility.Collapsed;
        badge.Show(Model.Locked ? 0 : Model.InboxCount);
        banner.Message = Model.Banner ?? "";
        banner.IsOpen = Model.Banner != null;
        // A sync problem about one vault (one this account can't open, say) offers to leave it.
        if (Model.BannerVault() is var (account, vault))
        {
            if (banner.ActionButton?.Tag as string != account + "/" + vault)
            {
                var leave = new Button { Content = "Leave…", Tag = account + "/" + vault };
                leave.Click += (_, _) => Dialogs.Leave(Model, root.XamlRoot!, account, vault);
                banner.ActionButton = leave;
            }
        }
        else banner.ActionButton = null;
        ShowToast(Model.Toast);
        // Only one dialog can be open at a time: the notice waits for the others.
        if (root.XamlRoot != null && VisualTreeHelper.GetOpenPopupsForXamlRoot(root.XamlRoot).Count == 0 && Model.TakeNotice() is { } notice) _ = ShowNotice(notice.Account, notice.Notice);
    }

    /// <summary>A notice from an account's server (a change to its terms, say), once: said to be from the server, as plain text.</summary>
    async Task ShowNotice(uniffi.plaintext_ffi.AccountInfo a, uniffi.plaintext_ffi.NoticeInfo n)
    {
        Uri? url = n.Url != null && Uri.TryCreate(n.Url, UriKind.Absolute, out var u) && u.Scheme == "https" ? u : null;
        var host = a.Server.Contains("://") ? a.Server[(a.Server.IndexOf("://") + 3)..] : a.Server;
        var d = new ContentDialog
        {
            XamlRoot = root.XamlRoot,
            Title = $"A notice from {host}",
            // Focusable, so the dialog focuses the text rather than OK, and the arrow keys scroll it. The margin keeps
            // the focus outline off the first letters and the overlay scrollbar off the last.
            Content = new ScrollViewer { IsTabStop = true, Content = new TextBlock { Text = n.Text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, Margin = new Thickness(6, 4, 18, 4) }, MaxHeight = 400 },
            // No close button and no default one: it pops up after a render, and an Enter or Escape
            // meant for something else mustn't dismiss it unread. Escaped, it's offered again.
            PrimaryButtonText = "OK",
            SecondaryButtonText = url != null ? $"Read more on {url.Host}" : "",
        };
        ContentDialogResult r;
        try { r = await d.ShowAsync(); }
        catch (Exception) { Model.NoticeNotShown(a.Id, n.Id); return; } // another dialog is open: the next render offers it again
        // A lock or Escape closed it unread: it's offered again (after the unlock).
        if (Model.Locked || r == ContentDialogResult.None) { Model.NoticeNotShown(a.Id, n.Id); return; }
        _ = Model.DismissNotice(a.Id, n.Id);
        if (r == ContentDialogResult.Secondary && url != null) await Launcher.LaunchUriAsync(url);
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
        _ = Hide(t.Id, t.Undo != null || t.Long ? 5000 : 2500);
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
