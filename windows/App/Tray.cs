using System.Runtime.InteropServices;

namespace Plaintext;

/// <summary>
/// Plaintext's icon in the notification area and Quick Access's shortcut (Ctrl+Shift+Space by default), both on a
/// hidden window of their own: the menu needs its window in front, and that mustn't be the main one (its activation
/// asks Windows Hello on the lock screen and raises it). A click opens the main window; the menu has Quick Access,
/// Lock and Quit. It stays while Plaintext runs, the window closed included (Settings → Quick Access).
/// </summary>
sealed class Tray : IDisposable
{
    const uint Callback = 0x8000 + 1; // WM_APP + 1
    const int HotkeyId = 1;
    const uint WM_HOTKEY = 0x312, WM_CONTEXTMENU = 0x7B, NIN_SELECT = 0x400, NIN_KEYSELECT = 0x401;
    static readonly uint TaskbarCreated = RegisterWindowMessage("TaskbarCreated");

    readonly IntPtr hwnd;
    readonly IntPtr icon;
    readonly MainWindow window;
    readonly WndProc proc; // kept alive: Windows calls them while Plaintext runs
    readonly WinEventProc onForeground;
    readonly IntPtr hook;

    /// <summary>
    /// The last window that came to the front other than the taskbar and the desktop, Plaintext's own included: what
    /// the person was in before clicking the icon, which Quick Access opened from its menu types into.
    /// </summary>
    public IntPtr LastFront { get; private set; }

    /// <summary>The shortcuts Settings offers, as RegisterHotKey's modifiers (plus no-repeat) and key.</summary>
    public static readonly (string Name, uint Mods, uint Vk)[] Shortcuts = [("Ctrl+Shift+Space", 0x2 | 0x4, 0x20), ("Ctrl+Alt+Space", 0x2 | 0x1, 0x20)];

    /// <summary>Another app holds the chosen shortcut: Quick Access opens from the icon's menu only.</summary>
    public bool HotkeyTaken { get; private set; }
    /// <summary>The icon is in the notification area (Explorer is running).</summary>
    public bool Shown { get; private set; }

    public Tray(MainWindow window)
    {
        this.window = window;
        proc = (h, msg, w, l) => Handle(msg, w, l) ? IntPtr.Zero : DefWindowProc(h, msg, w, l);
        var cls = new WNDCLASS { lpfnWndProc = Marshal.GetFunctionPointerForDelegate(proc), hInstance = GetModuleHandle(null), lpszClassName = "PlaintextTray" };
        RegisterClass(ref cls);
        hwnd = CreateWindowEx(0x80 /* WS_EX_TOOLWINDOW */, "PlaintextTray", "Plaintext", 0, 0, 0, 0, 0, IntPtr.Zero, IntPtr.Zero, cls.hInstance, IntPtr.Zero);
        LastFront = Native.GetForegroundWindow();
        onForeground = (_, _, h, _, _, _, _) => { if (h != hwnd && !Shell(h)) LastFront = h; };
        hook = SetWinEventHook(0x3 /* EVENT_SYSTEM_FOREGROUND */, 0x3, IntPtr.Zero, onForeground, 0, 0, 0 /* WINEVENT_OUTOFCONTEXT */);
        icon = LoadImage(IntPtr.Zero, Path.Combine(AppContext.BaseDirectory, "plaintext.ico"), 1 /* IMAGE_ICON */, GetSystemMetrics(49), GetSystemMetrics(50), 0x10 /* LR_LOADFROMFILE */);
        Add();
        Bind();
    }

    /// <summary>(Re)register the shortcut Settings chose; "Off" registers none.</summary>
    public void Bind()
    {
        UnregisterHotKey(hwnd, HotkeyId);
        var key = window.Model.Store.QuickAccessKey;
        HotkeyTaken = Shortcuts.FirstOrDefault(s => s.Name == key) is { Name: not null } s && !RegisterHotKey(hwnd, HotkeyId, s.Mods | 0x4000 /* no repeat */, s.Vk);
    }

    /// <summary>The shortcut that opens Quick Access now, or null.</summary>
    public string? Hotkey => HotkeyTaken || Shortcuts.All(s => s.Name != window.Model.Store.QuickAccessKey) ? null : window.Model.Store.QuickAccessKey;

    /// <summary>Explorer's taskbar, its notification-area flyouts, the desktop: where the icon is clicked, not where anyone types.</summary>
    static bool Shell(IntPtr h)
    {
        if (Native.ProcessOf(h) is var pid && Native.ProcessOf(Native.ShellWindow) != pid) return false;
        var cls = new System.Text.StringBuilder(64);
        GetClassName(h, cls, cls.Capacity);
        return cls.ToString() != "CabinetWClass"; // a File Explorer window is somewhere to type
    }

    void Add()
    {
        var d = Data();
        // Already there (a second TaskbarCreated, say): updated instead.
        Shown = Shell_NotifyIcon(0 /* NIM_ADD */, ref d) || Shell_NotifyIcon(1 /* NIM_MODIFY */, ref d);
        d.uVersion = 4; // NOTIFYICON_VERSION_4: clicks come as NIN_SELECT and WM_CONTEXTMENU
        if (Shown) Shell_NotifyIcon(4 /* NIM_SETVERSION */, ref d);
    }

    NOTIFYICONDATA Data() => new()
    {
        cbSize = Marshal.SizeOf<NOTIFYICONDATA>(),
        hWnd = hwnd,
        uID = 1,
        uFlags = 0x1 | 0x2 | 0x4 | 0x80, // message, icon, tip, show the tip
        uCallbackMessage = Callback,
        hIcon = icon,
        szTip = "Plaintext",
        szInfo = "",
        szInfoTitle = "",
    };

    /// <summary>A Windows notification from the icon, for what Quick Access couldn't do once it had closed.</summary>
    public void Notify(string text)
    {
        if (!Shown) { window.Model.Say(text); return; }
        var d = Data();
        d.uFlags = 0x10; // NIF_INFO
        d.szInfoTitle = "Plaintext";
        d.szInfo = text;
        d.dwInfoFlags = 0x2; // NIIF_WARNING
        Shell_NotifyIcon(1 /* NIM_MODIFY */, ref d);
    }

    /// <summary>The hidden window's messages: true when it handled one.</summary>
    bool Handle(uint msg, IntPtr w, IntPtr l)
    {
        if (msg == TaskbarCreated) { Add(); return true; } // Explorer restarted and lost the icon
        if (msg == WM_HOTKEY && (int)w == HotkeyId)
        {
            var front = Native.GetForegroundWindow();
            // This hidden window stays in front after its menu was dismissed: the app before it is the one meant.
            if (front == hwnd) front = LastFront;
            // The taskbar or the desktop is nowhere to type: Quick Access opens without a target.
            if (Shell(front)) front = IntPtr.Zero;
            window.DispatcherQueue.TryEnqueue(() => window.ShowQuickAccess(front));
            return true;
        }
        if (msg != Callback) return false;
        switch ((uint)(l.ToInt64() & 0xFFFF))
        {
            case NIN_SELECT or NIN_KEYSELECT: window.DispatcherQueue.TryEnqueue(window.Raise); break;
            case WM_CONTEXTMENU: Menu(); break;
        }
        return true;
    }

    void Menu()
    {
        var m = CreatePopupMenu();
        AppendMenu(m, 0, 1, "Quick Access" + (Hotkey is { } k ? "\t" + k : ""));
        AppendMenu(m, 0, 2, "Open Plaintext");
        AppendMenu(m, window.Model.Locked ? 0x1u /* MF_GRAYED */ : 0, 3, "Lock");
        AppendMenu(m, 0x800 /* MF_SEPARATOR */, 0, null);
        AppendMenu(m, 0, 4, "Quit Plaintext");
        GetCursorPos(out var at);
        var front = LastFront;
        // The menu closes on a click elsewhere only if its window is in front (Shell_NotifyIcon's documented quirk).
        Native.SetForegroundWindow(hwnd);
        var chosen = TrackPopupMenuEx(m, 0x100 | 0x2 | 0x80 /* return the choice, right button, no notify */, at.X, at.Y, hwnd, IntPtr.Zero);
        PostMessage(hwnd, 0, IntPtr.Zero, IntPtr.Zero);
        DestroyMenu(m);
        window.DispatcherQueue.TryEnqueue(() =>
        {
            switch (chosen)
            {
                case 1: window.ShowQuickAccess(front); break;
                case 2: window.Raise(); break;
                case 3: window.Model.Lock(); break;
                case 4: window.Quit(); break;
            }
        });
    }

    public void Dispose()
    {
        UnregisterHotKey(hwnd, HotkeyId);
        var d = Data();
        Shell_NotifyIcon(2 /* NIM_DELETE */, ref d);
        Shown = false;
        if (icon != IntPtr.Zero) DestroyIcon(icon);
        UnhookWinEvent(hook);
        DestroyWindow(hwnd);
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct NOTIFYICONDATA
    {
        public int cbSize;
        public IntPtr hWnd;
        public uint uID;
        public uint uFlags;
        public uint uCallbackMessage;
        public IntPtr hIcon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string szTip;
        public uint dwState;
        public uint dwStateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string szInfo;
        public uint uVersion;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string szInfoTitle;
        public uint dwInfoFlags;
        public Guid guidItem;
        public IntPtr hBalloonIcon;
    }

    struct POINT { public int X, Y; }

    delegate IntPtr WndProc(IntPtr h, uint msg, IntPtr w, IntPtr l);
    delegate void WinEventProc(IntPtr hook, uint ev, IntPtr h, int obj, int child, uint thread, uint time);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct WNDCLASS
    {
        public uint style;
        public IntPtr lpfnWndProc;
        public int cbClsExtra, cbWndExtra;
        public IntPtr hInstance, hIcon, hCursor, hbrBackground;
        public string? lpszMenuName;
        public string lpszClassName;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "RegisterClassW")] static extern ushort RegisterClass(ref WNDCLASS c);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "CreateWindowExW")] static extern IntPtr CreateWindowEx(uint exStyle, string cls, string title, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll", EntryPoint = "DefWindowProcW")] static extern IntPtr DefWindowProc(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr h);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandle(string? name);
    [DllImport("user32.dll")] static extern IntPtr SetWinEventHook(uint min, uint max, IntPtr module, WinEventProc proc, uint pid, uint thread, uint flags);
    [DllImport("user32.dll")] static extern bool UnhookWinEvent(IntPtr hook);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, System.Text.StringBuilder cls, int max);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, EntryPoint = "Shell_NotifyIconW")] static extern bool Shell_NotifyIcon(uint message, ref NOTIFYICONDATA data);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr LoadImage(IntPtr instance, string name, uint type, int cx, int cy, uint flags);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);
    [DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr h, int id, uint mods, uint vk);
    [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr h, int id);
    [DllImport("user32.dll")] static extern IntPtr CreatePopupMenu();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool AppendMenu(IntPtr menu, uint flags, nuint id, string? text);
    [DllImport("user32.dll")] static extern int TrackPopupMenuEx(IntPtr menu, uint flags, int x, int y, IntPtr h, IntPtr p);
    [DllImport("user32.dll")] static extern bool DestroyMenu(IntPtr menu);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out POINT p);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
}
