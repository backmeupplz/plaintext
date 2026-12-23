using Microsoft.UI;
using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using uniffi.plaintext_ffi;
using Windows.System;
using WinRT.Interop;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Quick Access: Ctrl+Shift+Space anywhere (or the notification-area icon) opens a search over every unlocked account,
/// above whatever app is in front. Enter types the chosen login's username and password into that app (Auto-Type),
/// and Ctrl+Enter its one-time code; it can also copy them or open the item in the main window. Locked, it offers Windows Hello or the main window and
/// shows nothing else. It closes when it loses the focus, after an action, with Esc and when Plaintext locks.
/// </summary>
sealed class QuickAccessWindow : Window
{
    readonly Model model;
    readonly MainWindow main;
    public IntPtr Hwnd { get; }
    readonly Grid root = new() { Padding = new Thickness(12) };
    readonly TextBox search = new() { PlaceholderText = L("Search Plaintext"), FontSize = 16 };
    readonly ListView list = new() { SelectionMode = ListViewSelectionMode.Single, Margin = new Thickness(0, 8, 0, 8) };
    readonly StackPanel footer = new() { Spacing = 6 };
    readonly Border locked = new() { Padding = new Thickness(12, 24, 12, 12) };
    /// <summary>The app in front when Quick Access opened, which Auto-Type types into; zero when that was Plaintext itself.</summary>
    IntPtr target;
    /// <summary>The target's process: a window handle Windows gave to another app since (the first one closed) isn't typed into.</summary>
    uint targetProcess;
    string targetTitle = "";
    bool open;
    bool queued;
    bool filling;

    public QuickAccessWindow(Model model, MainWindow main)
    {
        this.model = model;
        this.main = main;
        Title = L("Plaintext Quick Access");
        Hwnd = WindowNative.GetWindowHandle(this);
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "plaintext.ico"));
        var p = OverlappedPresenter.Create();
        p.IsResizable = false;
        p.IsMaximizable = false;
        p.IsMinimizable = false;
        p.IsAlwaysOnTop = true;
        p.SetBorderAndTitleBar(true, false);
        AppWindow.SetPresenter(p);
        AppWindow.IsShownInSwitchers = false;

        AutomationProperties.SetName(search, L("Search Plaintext"));
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.Children.Add(search);
        Grid.SetRow(list, 1);
        root.Children.Add(list);
        Grid.SetRow(locked, 1);
        root.Children.Add(locked);
        Grid.SetRow(footer, 2);
        root.Children.Add(footer);
        Content = root;
        Ui.Localize(root);

        search.TextChanged += (_, _) => { model.Touch(); Fill(); };
        list.SelectionChanged += (_, _) => { if (!filling) Footer(); };
        list.DoubleTapped += (_, _) => Default();
        root.AddHandler(UIElement.PreviewKeyDownEvent, new KeyEventHandler(OnKey), true);
        root.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, _) => model.Touch()), true);

        // It goes when another app comes to the front (not for the Windows Hello prompt it opened), and that counts as
        // Plaintext going to the background for "Lock immediately", as the main window's does.
        Activated += (_, e) =>
        {
            if (e.WindowActivationState != WindowActivationState.Deactivated || model.External) return;
            Hide();
            DispatcherQueue.TryEnqueue(() => { if (!Native.OursInFront()) model.Backgrounded(); });
        };
        AppWindow.Closing += (_, e) => { e.Cancel = true; Hide(); }; // Alt+F4 hides it; it's made once
        model.Changed += () =>
        {
            if (!open || queued) return;
            queued = true;
            DispatcherQueue.TryEnqueue(() => { queued = false; if (open) Refresh(); });
        };
        Screenshots.Watch(root, "quick.txt");
    }

    /// <summary>Open over <paramref name="front"/> (the app the person was in), or bring it back if it's open.</summary>
    public void Show(IntPtr front)
    {
        if (!open)
        {
            target = front != IntPtr.Zero && Native.IsWindow(front) && Native.ProcessOf(front) != (uint)Environment.ProcessId ? front : IntPtr.Zero;
            targetTitle = target == IntPtr.Zero ? "" : Native.TitleOf(target);
            targetProcess = target == IntPtr.Zero ? 0 : Native.ProcessOf(target);
            search.Text = "";
            Place(target != IntPtr.Zero ? target : main.Hwnd);
        }
        open = true;
        ApplyCapture();
        root.Background = P.Bg;
        Refresh();
        AppWindow.Show();
        Activate();
        Native.SetForegroundWindow(Hwnd);
        search.Focus(FocusState.Programmatic);
        // The shortcut means "I want an item": a locked Plaintext asks Windows Hello right away.
        if (model.Locked && CanHello && !model.Unlocking) Unlock();
    }

    public void Hide()
    {
        if (!open) return;
        open = false;
        AppWindow.Hide();
        list.Items.Clear(); // nothing of the vaults stays drawn in a hidden window
        footer.Children.Clear();
        search.Text = "";
    }

    public void ApplyCapture() => Native.SetWindowDisplayAffinity(Hwnd, model.Store.HideFromCapture ? Native.WDA_EXCLUDEFROMCAPTURE : Native.WDA_NONE);

    /// <summary>Centered on the screen of the app it opened over, a fifth of the way down.</summary>
    void Place(IntPtr over)
    {
        var area = DisplayArea.GetFromWindowId(Win32Interop.GetWindowIdFromWindow(over), DisplayAreaFallback.Primary).WorkArea;
        var scale = Native.GetDpiForWindow(over) is var dpi and > 0 ? dpi / 96.0 : 1;
        var w = Math.Min((int)(640 * scale), area.Width);
        var h = Math.Min((int)(460 * scale), area.Height);
        AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(area.X + (area.Width - w) / 2, area.Y + area.Height / 5, w, h));
    }

    bool CanHello => model.Store.Hello && model.HelloAvailable && model.Store.AnySession();
    bool Usable => !model.Locked && !model.Onboarding && model.Known.Count > 0;

    void Unlock() => model.Act("quick-access-unlock", async () =>
    {
        await model.UnlockWithHello();
        // The prompt took the focus; give it back so typing goes on in the search.
        if (open && Usable) { Activate(); Native.SetForegroundWindow(Hwnd); search.Focus(FocusState.Programmatic); }
        // Unlocked, it stays unless the person went to another app during the prompt (no unlocked list left on top); still
        // locked (the prompt cancelled, the main window in front), it goes unless it's in front.
        var front = Native.GetForegroundWindow();
        if (open && (Usable ? front != IntPtr.Zero && !Native.OursInFront() : front != Hwnd)) { Hide(); if (!Native.OursInFront()) model.Backgrounded(); }
    });

    void Refresh()
    {
        var usable = Usable;
        search.IsEnabled = usable;
        list.Visibility = usable ? Visibility.Visible : Visibility.Collapsed;
        footer.Visibility = usable ? Visibility.Visible : Visibility.Collapsed;
        locked.Visibility = usable ? Visibility.Collapsed : Visibility.Visible;
        if (usable) { locked.Child = null; Fill(); return; }
        list.Items.Clear();
        footer.Children.Clear();
        var col = Col(12);
        if (model.Known.Count == 0 || model.Onboarding)
        {
            col.Children.Add(Title(L("Plaintext isn't set up yet"), 20));
            col.Children.Add(Primary(L("Open Plaintext"), OpenMain));
        }
        else
        {
            col.Children.Add(Title(L("Plaintext is locked"), 20));
            if (model.Banner != null && !model.Unlocking) col.Children.Add(ErrorNote(model.Banner));
            if (CanHello) col.Children.Add(Primary(model.Unlocking ? L("Waiting for Windows Hello…") : L("Unlock with Windows Hello"), Unlock, enabled: !model.Unlocking));
            col.Children.Add(CanHello ? Secondary(L("Unlock with password"), OpenMain) : Primary(L("Open Plaintext to unlock"), OpenMain));
        }
        locked.Child = col;
    }

    void OpenMain()
    {
        model.HelloAsked = DateTime.UtcNow; // the person chose the password: the lock screen doesn't ask Windows Hello first
        Hide();
        main.Raise();
    }

    /// <summary>The results: what the search finds in every unlocked account, or with nothing typed, the items for the app below first.</summary>
    void Fill()
    {
        if (!open || !Usable) return;
        var q = search.Text.Trim();
        var all = model.Core.Items(null, null, q, false);
        var items = (q.Length == 0 ? AutoType.Rank(all, targetTitle) : [.. all]).Take(50).ToList();
        var was = Selected;
        var multi = model.Accounts.Length > 1 || model.Vaults.Length > 1;
        filling = true;
        list.Items.Clear();
        foreach (var s in items)
        {
            var secondary = multi ? string.Join(" · ", new[] { s.Subtitle, s.VaultName }.Where(x => x.Length > 0)) : s.Subtitle;
            var text = Col(2, T(Text.Untitled(s.Title), 14, semibold: true, wrap: false), secondary.Length > 0 ? T(secondary, 13, P.Muted, wrap: false) : null);
            text.VerticalAlignment = VerticalAlignment.Center;
            var item = new ListViewItem { Content = Row(12, Icons.Tile(model, s, 32), text), Tag = s, MinHeight = 48, HorizontalContentAlignment = HorizontalAlignment.Stretch };
            AutomationProperties.SetName(item, Text.Untitled(s.Title) + (secondary.Length > 0 ? ", " + secondary : ""));
            list.Items.Add(item);
        }
        if (items.Count == 0) list.Items.Add(new ListViewItem { Content = Muted(q.Length == 0 ? L("No items yet") : Lf("Nothing matches “{query}”.", ("query", q))), IsEnabled = false });
        list.SelectedItem = list.Items.OfType<ListViewItem>().FirstOrDefault(i => i.Tag is ItemSummary s && was != null && Same(s, was))
            ?? list.Items.OfType<ListViewItem>().FirstOrDefault(i => i.Tag is ItemSummary);
        filling = false;
        Footer();
    }

    static bool Same(ItemSummary a, ItemSummary b) => a.AccountId == b.AccountId && a.VaultId == b.VaultId && a.Id == b.Id;
    ItemSummary? Selected => (list.SelectedItem as ListViewItem)?.Tag as ItemSummary;
    static ItemRef Ref(ItemSummary s) => new(s.AccountId, s.VaultId, s.Id);
    bool CanType(ItemSummary s) => target != IntPtr.Zero && (s.HasUsername || s.HasPassword);
    bool CanTypeCode(ItemSummary s) => target != IntPtr.Zero && s.HasTotp;

    /// <summary>What the selected item can do, each with its key in the tooltip.</summary>
    void Footer()
    {
        footer.Children.Clear();
        if (Selected is not { } s) return;
        var buttons = Row(8);
        void Add(string text, string keys, Action act, bool accent = false)
        {
            var b = new Button { Content = text, CornerRadius = new CornerRadius(6) };
            if (accent) b.Style = (Style)Application.Current.Resources["AccentButtonStyle"];
            ToolTipService.SetToolTip(b, keys);
            AutomationProperties.SetAcceleratorKey(b, keys);
            b.Click += (_, _) => act();
            buttons.Children.Add(b);
        }
        if (CanType(s)) Add(L("Auto-Type"), "Enter", () => Type(s), accent: true);
        if (CanTypeCode(s)) Add(L("Type one-time code"), CanType(s) ? "Ctrl+Enter" : "Enter", () => TypeCode(s), accent: !CanType(s));
        if (s.HasPassword) Add(L("Copy password"), "Ctrl+C", () => Copy(s, "password"));
        if (s.HasUsername) Add(L("Copy username"), "Ctrl+Shift+C", () => Copy(s, "username"));
        if (s.HasTotp) Add(L("Copy one-time code"), "Ctrl+Alt+C", () => Copy(s, "totp"));
        var typing = CanType(s) || CanTypeCode(s);
        Add(L("Open in Plaintext"), typing ? "Ctrl+O" : "Enter", () => OpenItem(s), accent: !typing);
        if (typing) footer.Children.Add(T(targetTitle.Length > 0 ? Lf("Types into {name}", ("name", Shorten(targetTitle))) : L("Types into the app you were in"), 12, P.Muted, wrap: false));
        footer.Children.Add(new ScrollViewer { Content = buttons, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto, VerticalScrollBarVisibility = ScrollBarVisibility.Disabled });
    }

    static string Shorten(string title) => title.Length > 60 ? title[..(char.IsHighSurrogate(title[58]) ? 58 : 59)] + "…" : title;

    void Default()
    {
        if (Selected is not { } s) return;
        if (CanType(s)) Type(s); else if (CanTypeCode(s)) TypeCode(s); else OpenItem(s);
    }

    void Copy(ItemSummary s, string which)
    {
        Hide();
        // The main window's toast would go unseen.
        if (!model.CopyField(Ref(s), which, quick: true)) main.Notify(Model.CopyFailed);
    }

    void OpenItem(ItemSummary s)
    {
        Hide();
        main.OpenItem(Ref(s));
    }

    void Type(ItemSummary s) => Type(() => model.Item(Ref(s)) is { } d ? AutoType.Strokes(s.HasUsername ? d.Username : "", s.HasPassword ? d.Password : "") : null);

    /// <summary>The login's one-time code, typed as the login is.</summary>
    void TypeCode(ItemSummary s) => Type(() => model.Item(Ref(s)) is { } d && Ffi.TotpCode(d.Totp) is { } t ? AutoType.Strokes(t.Code, "") : null);

    /// <summary>
    /// Auto-Type: close, give the app below the focus back, wait for the keys of the shortcut to be let go, and type. What
    /// goes wrong after Quick Access has closed is said in a Windows notification.
    /// </summary>
    async void Type(Func<List<Stroke>?> what)
    {
        var to = target;
        var name = Shorten(targetTitle);
        var named = name.Length > 0;
        // Enter's repeats would reach the app before the keys and submit its form empty.
        for (var i = 0; i < 60 && Native.KeyDown(0x0D); i++) await Task.Delay(50);
        // It closed (or opened again over another app), Plaintext locked, or Enter is still held: nothing typed.
        if (!open || model.Locked || target != to || Native.KeyDown(0x0D)) return;
        Hide();
        try
        {
            if (!Native.IsWindow(to) || Native.ProcessOf(to) != targetProcess) { main.Notify(named ? Lf("Plaintext typed nothing, because {name} has closed.", ("name", name)) : L("Plaintext typed nothing, because the app you were in has closed.")); return; }
            if (Native.Elevated(to)) { main.Notify(named ? Lf("Windows doesn't let Plaintext type into {name}, which runs as administrator. Copy the password from Quick Access instead.", ("name", name)) : L("Windows doesn't let Plaintext type into the app you were in, which runs as administrator. Copy the password from Quick Access instead.")); return; }
            Native.SetForegroundWindow(to);
            for (var i = 0; i < 60 && (Native.GetForegroundWindow() != to || Native.ModifiersDown()); i++) await Task.Delay(50);
            if (Native.GetForegroundWindow() != to) { main.Notify(named ? Lf("Plaintext couldn't bring {name} to the front, so it typed nothing.", ("name", name)) : L("Plaintext couldn't bring the app you were in to the front, so it typed nothing.")); return; }
            if (Native.ModifiersDown()) { main.Notify(L("A key was still held, so Plaintext typed nothing. Let go of it and try again.")); return; }
            // Read only now: a one-time code is the current one, and nothing is typed if Plaintext locked meanwhile.
            if (model.Locked || what() is not { } keys) return;
            if (!Native.Type(keys)) main.Notify(named ? Lf("Windows stopped Plaintext from typing into {name}.", ("name", name)) : L("Windows stopped Plaintext from typing into the app you were in."));

            model.Touch();
        }
        catch (Exception e) { main.Notify(Text.Error(e)); }
    }

    void OnKey(object sender, KeyRoutedEventArgs e)
    {
        model.Touch();
        static bool Down(VirtualKey k) => InputKeyboardSource.GetKeyStateForCurrentThread(k).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down);
        if (e.Key == VirtualKey.Escape) { Hide(); e.Handled = true; return; }
        if (e.Key == VirtualKey.Enter && e.KeyStatus.WasKeyDown) { e.Handled = true; return; } // a held Enter types once
        // AltGr is Ctrl+Alt to Windows: with it down, the key is a letter for the search (ć, ó on a Polish keyboard).
        if (Down(VirtualKey.RightMenu)) return;
        bool ctrl = Down(VirtualKey.Control), shift = Down(VirtualKey.Shift), alt = Down(VirtualKey.Menu);
        var focus = FocusManager.GetFocusedElement(root.XamlRoot);
        // On a button Enter presses that button; anywhere else it's the selected item's action.
        var inList = focus is not Microsoft.UI.Xaml.Controls.Primitives.ButtonBase;
        if (Selected is not { } s) return;
        Action? act = e.Key switch
        {
            VirtualKey.Enter when inList && !ctrl && !alt => Default,
            VirtualKey.Enter when inList && ctrl && !alt && !shift && CanType(s) && CanTypeCode(s) => () => TypeCode(s),
            VirtualKey.Down or VirtualKey.Up when ReferenceEquals(focus, search) => () => Move(e.Key == VirtualKey.Down ? 1 : -1),
            // Ctrl+C copies the search's own text while some of it is selected.
            VirtualKey.C when ctrl && (!ReferenceEquals(focus, search) || search.SelectionLength == 0) =>
                alt ? (s.HasTotp ? () => Copy(s, "totp") : null)
                : shift ? (s.HasUsername ? () => Copy(s, "username") : null)
                : s.HasPassword ? () => Copy(s, "password") : null,
            VirtualKey.O when ctrl && !alt => () => OpenItem(s),
            _ => null,
        };
        if (act == null) return;
        act();
        e.Handled = true;
    }

    void Move(int by)
    {
        var rows = list.Items.OfType<ListViewItem>().Where(i => i.Tag is ItemSummary).ToList();
        if (rows.Count == 0) return;
        var at = rows.IndexOf(list.SelectedItem as ListViewItem ?? rows[0]);
        var next = rows[Math.Clamp(at + by, 0, rows.Count - 1)];
        list.SelectedItem = next;
        list.ScrollIntoView(next);
    }
}
