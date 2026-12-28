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
    readonly ProgressBar progress = new() { Maximum = 100, MinHeight = 3, VerticalAlignment = VerticalAlignment.Top, Visibility = Visibility.Collapsed };
    readonly Border toast = new() { VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(16, 16, 16, 32), CornerRadius = new CornerRadius(12), Visibility = Visibility.Collapsed };
    IScreen? screen;
    long shownToast;
    readonly Native.SubclassProc subclass; // kept alive: Windows calls it for the window's lifetime
    readonly Tray? tray;
    readonly TaskbarBadge badge;
    QuickAccessWindow? quick;
    bool quitting;
    /// <summary>Quitting, hidden, once a Save is kept here (<see cref="Model.Saving"/>).</summary>
    bool waitingToQuit;
    /// <summary>The browser extension's host and the CLI reach the app here.</summary>
    public readonly ClientPipe Pipe;
    public readonly SshPipe Ssh;
    public readonly Updater Updater;
    /// <summary>What to do once this has quit: start the update.</summary>
    Action? quit;

    /// <summary>
    /// Where the data lives: PLAINTEXT_HOME moves it (a second profile, a test run); by default it's in the user's local,
    /// unroamed app data. The Store build has it in its package's folder, said by its real path, which other apps can open
    /// attachments at: in LocalCache, as Windows backs LocalState up to the cloud.
    /// </summary>
    public static readonly string DataDir = Path.GetFullPath(Environment.GetEnvironmentVariable("PLAINTEXT_HOME") is { Length: > 0 } home ? home
        : Path.Combine(Native.StoreBuild ? Windows.Storage.ApplicationData.Current.LocalCacheFolder.Path : Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Plaintext"));

    /// <summary>Bring the window to the front, restored if it was minimized (Plaintext started again, say).</summary>
    public void Raise()
    {
        AppWindow.Show(); // closed to the notification area
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } op) op.Restore();
        Activate();
        Native.SetForegroundWindow(Hwnd);
        // Windows keeps the keyboard with the app the person is in (a terminal whose ssh asks for a key), and would leave
        // this behind it, unseen: it comes above the other windows all the same.
        if (Native.OursInFront()) return;
        Native.PutAfter(Hwnd, Native.TopMost);
        Native.PutAfter(Hwnd, Native.NoTopMost);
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
        Model.Locate = () => Location.Find(Model);

        root.Children.Add(host);
        root.Children.Add(progress);
        root.Children.Add(banner);
        root.Children.Add(toast);
        Content = root;
        Ui.Localize(root);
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
        // Closing leaves Plaintext in the notification area (Settings → Quick Access), unless it's set to quit: unlocked, so
        // paired browsers and Quick Access keep working until the idle time or Windows locks, or locked if set to.
        AppWindow.Closing += (_, e) =>
        {
            if (quitting) return;
            if (!Model.Store.KeepInTray || tray?.Shown != true) { e.Cancel = HoldQuit(); return; }
            e.Cancel = true;
            quick?.Hide();
            AppWindow.Hide();
            Away?.Invoke();
            // As quitting did: Quick Access then asks Windows Hello. "Lock immediately" locks here too, clearing a copied
            // secret and opened attachments at once, as closing always did.
            if (Model.Store.LockOnClose || Model.Store.AutoLockMinutes == 0) Model.Lock();
            // A dialog left open unseen would block the ones a paired browser or a passkey asks for meanwhile.
            else if (root.XamlRoot != null) ClosePopups();
        };
        // A copied secret isn't left behind for the next app. Quick Access, hidden, would keep the app running.
        Closed += (_, _) =>
        {
            Model.ClearClipboard();
            Model.WipeOpened();
            tray?.Dispose();
            try { quit?.Invoke(); } catch (Exception) { /* no PowerShell: Plaintext is quit, and opens as it was */ }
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
        // *Minimize after copying*, once the click or key that copied is done; the app behind comes to the front. "Lock
        // immediately" locks then as any minimizing does, keeping the copy.
        Model.ValueCopied += () => DispatcherQueue.TryEnqueue(() => (AppWindow.Presenter as OverlappedPresenter)?.Minimize());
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
                // The decrypted screen goes now too, not when the queued redraw runs after waking. Windows Hello isn't
                // asked for as the PC goes to sleep.
                Model.HelloAsked = DateTime.UtcNow;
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
        Ssh = new SshPipe(this, Pipe.Clients);
        Updater = new Updater(this);

        // Many changes in a row draw once.
        var queued = false;
        Model.Changed += () =>
        {
            if (queued) return;
            queued = true;
            DispatcherQueue.TryEnqueue(() => { queued = false; Render(); });
        };
        // An agent's session waiting at a vault set to Ask me first: a Windows notification that opens the Inbox (the
        // Inbox's badge and count show it anyway).
        Model.NewApproval += x => DispatcherQueue.TryEnqueue(() => tray?.Notify(L("Allow or turn down this session in Plaintext's Inbox."),
            x.VaultName.Length > 0 ? Lf("{name} asks to open {vault}", ("name", x.Agent), ("vault", Text.VaultName(x.VaultName))) : Lf("{name} asks to open a vault", ("name", x.Agent)),
            () => { Raise(); if (screen is HomeScreen h) h.ShowInbox(); }, x.Id));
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

    /// <summary>An item link or a one-time code's, from Windows. The one Plaintext was started with waits for the window's first draw: redrawing the screen before it closes the app.</summary>
    public void OpenLink(string link)
    {
        if (root.IsLoaded) Model.OpenLink(link);
        else root.Loaded += (_, _) => DispatcherQueue.TryEnqueue(() => Model.OpenLink(link));
    }

    /// <summary>A dialog or menu is open. Not a tooltip, which stays as long as its button has the focus.</summary>
    bool Covered => VisualTreeHelper.GetOpenPopupsForXamlRoot(root.XamlRoot).Any(p => p.Child is not ToolTip);

    bool linkWaits;

    /// <summary>
    /// An item link opened (<see cref="Model.OpenLink"/>) shows its item, once unlocked and with no dialog open: only one
    /// can be, and the editor may ask about its changes. A one-time code's asks which login it goes in.
    /// </summary>
    async void FollowLink()
    {
        if (Model.Link == null || linkWaits || root.XamlRoot == null) return;
        linkWaits = true;
        while (screen is HomeScreen && Covered) await Task.Delay(200);
        linkWaits = false;
        if (screen is not HomeScreen h) return;
        if (Model.TakeCode() is { } code) h.AddCode(code);
        else if (Model.TakeLink() is { } item) h.Show(item);
    }

    /// <summary>The icon's "Quit Plaintext", or a newer version started: closes for real, whatever closing the window is set to do. <paramref name="then"/> runs as it goes.</summary>
    public void Quit(Action? then = null)
    {
        if (HoldQuit(then)) return;
        quit = then;
        quitting = true;
        Close(); // AppWindow.Closing hears only of the person closing the window
    }

    /// <summary>Whether quitting now would lose something: it then asks about it in the window, or quits by itself once that's kept.</summary>
    bool HoldQuit(Action? then = null)
    {
        if (waitingToQuit) return true;
        // An import cut short: its dialog asks, and a stop ends it after the item it's on. With the dialog gone (a lock
        // or closing the window closes it), the import goes on and quitting has to wait for it.
        if (Model.Importing)
        {
            Raise();
            if (!Dialogs.AskStopImport()) Model.Flash(L("Still importing the last file"), asked: true, @long: true);
            return true;
        }
        // Changes in the editor, which may be open in the hidden window.
        if (screen is HomeScreen home && home.AskFirst(() => Quit(then))) { Raise(); return true; }
        // A Save not kept on this PC yet (it waits for a sync's request): quitting waits for it, hidden. Refused meanwhile,
        // its editor is open again with what was typed, and the window comes back instead.
        if (Model.Saving == 0) return false;
        waitingToQuit = true;
        quick?.Hide();
        AppWindow.Hide();
        var refused = Model.SavesRefused;
        DispatcherQueue.TryEnqueue(async () =>
        {
            while (Model.Saving > 0) await Task.Delay(50);
            waitingToQuit = false;
            if (Model.SavesRefused != refused) AppWindow.Show();
            else Quit(then);
        });
        return true;
    }

    /// <summary>Something to tell the person while no Plaintext window may be showing: a Windows notification from the icon.</summary>
    public void Notify(string text)
    {
        if (tray?.Notify(text) != true) Model.Say(text);
    }

    /// <summary>News, from the icon only: what <paramref name="click"/> opens shows it too.</summary>
    public void Notify(string text, string title, Action click) => tray?.Notify(text, title, click);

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
        Icons.Sync(Model); // a lock or the setting changing forgets the website icons at once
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

        // Work a click started, over a thin bar that fills a step at a time (UI.md "Loading"): nothing for a quick one.
        var running = Model.Running.Count > 0 && !Model.Locked;
        if (running && progress.Visibility != Visibility.Visible)
        {
            progress.Tag = Model.Running.Min(Model.Started);
            progress.Value = 0;
            progress.Opacity = 0;
            progress.Visibility = Visibility.Visible;
            Ui.Tick(progress);
            if (!Ui.Animations) progress.Opacity = 1;
        }
        else if (!running) progress.Visibility = Visibility.Collapsed;
        badge.Show(Model.Locked ? 0 : Model.InboxCount);
        if (tray?.Approval is { } asked && (Model.Locked || !Model.Accounts.Any(a => Model.Approvals(a.Id).Any(x => x.Id == asked)))) tray.Withdraw();
        banner.Message = Model.Banner ?? "";
        banner.IsOpen = Model.Banner != null;
        // A sync problem about one vault offers to leave it (one this account can't open, say), or to review the changes
        // to it this PC can't send any more.
        if (Model.BannerVault() is var (account, vault, unsent))
        {
            var tag = $"{account}/{vault}/{unsent}";
            if (banner.ActionButton?.Tag as string != tag)
            {
                var act = new Button { Content = unsent ? L("Review…") : L("Leave…"), Tag = tag };
                act.Click += (_, _) =>
                {
                    if (unsent) Dialogs.ReviewUnsent(Model, root.XamlRoot!, account, vault);
                    else Dialogs.Leave(Model, root.XamlRoot!, account, vault);
                };
                banner.ActionButton = act;
            }
        }
        else banner.ActionButton = null;
        ShowToast(Model.Toast);
        NextNotice();
        FollowLink();
    }

    /// <summary>
    /// A server's notice waiting, shown: only one dialog can be open at a time, so it waits for the others, and for the
    /// window to be back in sight (one open over the hidden window would refuse what a paired browser asks meanwhile),
    /// until the next redraw.
    /// </summary>
    void NextNotice()
    {
        if (root.XamlRoot != null && !OutOfSight && !Covered && Model.TakeNotice() is { } notice) _ = ShowNotice(notice.Account, notice.Notice);
    }

    /// <summary>A notice from an account's server (a change to its terms, say), once: said to be from the server, as plain text.</summary>
    async Task ShowNotice(uniffi.plaintext_ffi.AccountInfo a, uniffi.plaintext_ffi.NoticeInfo n)
    {
        Uri? url = n.Url != null && Uri.TryCreate(n.Url, UriKind.Absolute, out var u) && u.Scheme == "https" ? u : null;
        var host = a.Server.Contains("://") ? a.Server[(a.Server.IndexOf("://") + 3)..] : a.Server;
        var d = new ContentDialog
        {
            XamlRoot = root.XamlRoot,
            Title = Lf("A notice from {server}", ("server", host)),
            // Focusable, so the dialog focuses the text rather than OK, and the arrow keys scroll it. The margin keeps
            // the focus outline off the first letters and the overlay scrollbar off the last.
            Content = new ScrollViewer { IsTabStop = true, Content = new TextBlock { Text = n.Text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, Margin = new Thickness(6, 4, 18, 4) }, MaxHeight = 400 },
            // No close button and no default one: it pops up after a render, and an Enter or Escape
            // meant for something else mustn't dismiss it unread. Escaped, it's offered again.
            PrimaryButtonText = L("OK"),
            SecondaryButtonText = url != null ? Lf("Read more on {host}", ("host", url.Host)) : "",
        }.Localized();
        ContentDialogResult r;
        try { r = await d.ShowAsync(); }
        catch (Exception) { Model.NoticeNotShown(a.Id, n.Id); return; } // another dialog is open: the next render offers it again
        // A lock or Escape closed it unread: it's offered again (after the unlock).
        if (Model.Locked || r == ContentDialogResult.None) { Model.NoticeNotShown(a.Id, n.Id); return; }
        _ = Model.DismissNotice(a.Id, n.Id);
        if (r == ContentDialogResult.Secondary && url != null) await Launcher.LaunchUriAsync(url);
    }

    public void ClosePopups()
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
            var undo = new Button { Content = Ui.T(L("Undo"), 14,
 Ui.P.Bg, bold: true), Background = new SolidColorBrush(Colors.Transparent), BorderThickness = new Thickness(0) };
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
        if (mods == VirtualKeyModifiers.None && e.Key is not (VirtualKey.Escape or VirtualKey.F5 or VirtualKey.F1)) return;
        if (screen?.Shortcut(e.Key, mods) == true) e.Handled = true;
    }
}
