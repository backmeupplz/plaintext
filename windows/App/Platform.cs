using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Security.Cryptography;
using System.Globalization;
using System.Text;
using Windows.ApplicationModel.DataTransfer;
using Windows.Security.Credentials;
using Windows.Security.Credentials.UI;
using Windows.Security.Cryptography;

namespace Plaintext;

/// <summary>DPAPI: what it seals opens only for this Windows user on this PC.</summary>
sealed class Dpapi : IProtector
{
    static readonly byte[] Entropy = "Plaintext"u8.ToArray();
    public byte[] Protect(byte[] data) => ProtectedData.Protect(data, Entropy, DataProtectionScope.CurrentUser);
    public byte[] Unprotect(byte[] data) => ProtectedData.Unprotect(data, Entropy, DataProtectionScope.CurrentUser);
}

/// <summary>
/// Windows Hello through a Hello key (KeyCredentialManager): its private half never leaves the TPM and signs only after
/// a face, fingerprint or PIN check. RSA PKCS#1 v1.5 signatures are deterministic, so the SHA-256 of its signature
/// over a fixed challenge is the same 32 bytes every time, and that seals the stored sessions (as KeePassXC does).
/// A reset Hello (a new PIN, say) makes a new key, and the old sessions then fail to open.
/// </summary>
sealed class WindowsHello(Func<IntPtr> window, Action<bool> external) : IHello
{
    const string Name = "Plaintext";
    static readonly byte[] Challenge = "Plaintext unlocks with Windows Hello, v1"u8.ToArray();

    public static async Task<bool> Available()
    {
        try { return await KeyCredentialManager.IsSupportedAsync(); }
        catch (Exception) { return false; }
    }

    public async Task<byte[]?> Key(bool create)
    {
        external(true);
        try
        {
            var open = await Raise(KeyCredentialManager.OpenAsync(Name).AsTask());
            KeyCredential cred;
            if (open.Status == KeyCredentialStatus.Success) cred = open.Credential;
            else if (open.Status == KeyCredentialStatus.NotFound && !create) throw new CryptographicException("The Hello key is gone.");
            else if (open.Status == KeyCredentialStatus.NotFound)
            {
                var made = await Raise(KeyCredentialManager.RequestCreateAsync(Name, KeyCredentialCreationOption.FailIfExists).AsTask());
                if (made.Status != KeyCredentialStatus.Success) return null;
                cred = made.Credential;
            }
            else return null;
            var signed = await Raise(cred.RequestSignAsync(CryptographicBuffer.CreateFromByteArray(Challenge)).AsTask());
            if (signed.Status != KeyCredentialStatus.Success) return null;
            var sig = signed.Result.ToArray();
            try { return SHA256.HashData(sig); }
            finally { CryptographicOperations.ZeroMemory(sig); }
        }
        finally { external(false); }
    }

    public async Task<bool> Confirm(string message, CancellationToken ct = default)
    {
        external(true);
        try
        {
            var r = await Raise(UserConsentVerifierInterop.RequestVerificationForWindowAsync(window(), message).AsTask(ct)).WaitAsync(ct);
            return r == UserConsentVerificationResult.Verified;
        }
        catch (Exception) { return false; }
        finally { external(false); }
    }

    public async Task Delete()
    {
        try { await KeyCredentialManager.DeleteAsync(Name); } catch (Exception) { /* none to delete */ }
    }

    /// <summary>
    /// The Windows Security prompt of a desktop app can open behind its window; bring it to the front while
    /// <paramref name="t"/> runs (it has no owner window to attach to).
    /// </summary>
    static async Task<T> Raise<T>(Task<T> t)
    {
        for (var i = 0; i < 20 && !t.IsCompleted; i++)
        {
            var h = FindWindow("Credential Dialog Xaml Host", null);
            if (h != IntPtr.Zero) { SetForegroundWindow(h); break; }
            await Task.WhenAny(t, Task.Delay(150));
        }
        return await t;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string cls, string? title);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
}

/// <summary>
/// The clipboard. A secret goes in with history and cloud sync off (Windows then also keeps it out of Win+V), with the
/// format clipboard managers such as Ditto skip (ExcludeClipboardContentFromMonitorProcessing), and is marked, so
/// clearing it later leaves alone whatever the person copied since.
/// </summary>
sealed class WinClipboard : IClipboard
{
    const string Mark = "Plaintext.Secret";

    public void Copy(string text, bool sensitive)
    {
        var p = new DataPackage();
        p.SetText(text);
        if (sensitive)
        {
            p.SetData(Mark, "1");
            p.SetData("ExcludeClipboardContentFromMonitorProcessing", "1");
        }
        if (!Clipboard.SetContentWithOptions(p, new ClipboardContentOptions { IsAllowedInHistory = !sensitive, IsRoamable = !sensitive }))
            throw new InvalidOperationException("The clipboard didn't take it.");
        // A secret isn't flushed, so it leaves the clipboard with Plaintext too; anything else stays after it closes.
        if (!sensitive) try { Clipboard.Flush(); } catch (Exception) { /* copied; it just won't outlive Plaintext */ }
    }

    public void ClearIfOurs()
    {
        if (Clipboard.GetContent().Contains(Mark)) Clipboard.Clear();
    }
}

/// <summary>Win32 bits WinUI doesn't cover.</summary>
static class Native
{
    [DllImport("user32.dll")] public static extern bool SetWindowDisplayAffinity(IntPtr h, uint affinity);
    public const uint WDA_NONE = 0, WDA_EXCLUDEFROMCAPTURE = 0x11;

    [DllImport("wtsapi32.dll")] public static extern bool WTSRegisterSessionNotification(IntPtr h, int flags);
    public const int WM_WTSSESSION_CHANGE = 0x2B1, WTS_SESSION_LOCK = 0x7, WM_ENDSESSION = 0x16;

    /// <summary>Sleep and hibernate announced to the window, on Modern Standby PCs too (DEVICE_NOTIFY_WINDOW_HANDLE).</summary>
    [DllImport("user32.dll")] public static extern IntPtr RegisterSuspendResumeNotification(IntPtr h, int flags);
    public const int WM_POWERBROADCAST = 0x218, PBT_APMSUSPEND = 0x4;

    public delegate IntPtr SubclassProc(IntPtr h, uint msg, IntPtr w, IntPtr l, IntPtr id, IntPtr data);
    [DllImport("comctl32.dll")] public static extern bool SetWindowSubclass(IntPtr h, SubclassProc proc, IntPtr id, IntPtr data);
    [DllImport("comctl32.dll")] public static extern IntPtr DefSubclassProc(IntPtr h, uint msg, IntPtr w, IntPtr l);

    public static string DeviceName => Environment.MachineName;

    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool AllowSetForegroundWindow(int pid);
    public const int ASFW_ANY = -1;
    public const int SHCNE_ASSOCCHANGED = 0x08000000;
    [DllImport("shell32.dll")] public static extern void SHChangeNotify(int what, uint flags, IntPtr a, IntPtr b);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int MessageBox(IntPtr h, string text, string caption, uint type);

    /// <summary>
    /// The Microsoft Store's package (windows/store/manifest.ps1): its manifest lacks the capability to write outside the
    /// package, so what it writes to HKCU and AppData stays inside and no browser can find the app.
    /// </summary>
    public static readonly bool StoreBuild = Passkeys.Packaged() && !File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "AppxManifest.xml")).Contains("Name=\"unvirtualizedResources\"");

    /// <summary>
    /// Keep Plaintext out of Windows Error Reporting: a crash report can carry the process's memory, unlocked vaults and
    /// keys included, to Microsoft or a dump folder. By its file name for this user, as WER matches it. That list is in
    /// HKCU, so in the Store build it does nothing, and the process's error mode says it instead: with it a crash ends
    /// the app with no report (checked on Windows 11 with exceptions, access violations, stack overflows, heap corruption
    /// and fail-fasts). Something that starts up with the app puts back the mode it found, for every thread, so it's said
    /// again every two seconds. A crash in between is reported, but without the heap.
    /// </summary>
    public static void NoCrashReports()
    {
        if (!StoreBuild)
        {
            try { WerAddExcludedApplication(Path.GetFileName(Environment.ProcessPath!), false); } catch (Exception) { /* reported as before */ }
            return;
        }
        WerSetFlags(1); // WER_FAULT_REPORTING_FLAG_NOHEAP
        errorMode = new(_ => SetErrorMode(GetErrorMode() | 2), null, 0, 2000); // SEM_NOGPFAULTERRORBOX
    }

    static System.Threading.Timer? errorMode; // kept: a collected timer stops

    [DllImport("wer.dll", CharSet = CharSet.Unicode)] static extern int WerAddExcludedApplication(string exe, bool allUsers);
    [DllImport("kernel32.dll")] static extern int WerSetFlags(uint flags);
    [DllImport("kernel32.dll")] static extern uint GetErrorMode();
    [DllImport("kernel32.dll")] static extern uint SetErrorMode(uint mode);
    public const uint MB_ICONERROR = 0x10;
    /// <summary>MB_RTLREADING | MB_RIGHT in Arabic.</summary>
    public static uint MessageBoxRtl => L10n.Rtl ? 0x100000u | 0x80000u : 0;

    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();

    public const nint TopMost = -1, NoTopMost = -2;
    /// <summary>Puts <paramref name="h"/> right behind <paramref name="after"/>, where and as big as it is, without the keyboard.</summary>
    public static void PutAfter(IntPtr h, IntPtr after) => SetWindowPos(h, after, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010); // NOSIZE, NOMOVE, NOACTIVATE
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint flags);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder text, int max);
    [DllImport("user32.dll")] static extern short GetAsyncKeyState(int vk);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    /// <summary>The desktop's window, which Explorer's shell (taskbar included) owns.</summary>
    public static IntPtr ShellWindow => GetShellWindow();
    [DllImport("user32.dll")] static extern IntPtr GetShellWindow();

    public static uint ProcessOf(IntPtr h) { GetWindowThreadProcessId(h, out var pid); return pid; }

    /// <summary>One of Plaintext's own windows (the main one, Quick Access, a file dialog) is in front.</summary>
    public static bool OursInFront() => ProcessOf(GetForegroundWindow()) == (uint)Environment.ProcessId;

    public static string TitleOf(IntPtr h)
    {
        var sb = new StringBuilder(512);
        GetWindowText(h, sb, sb.Capacity);
        return sb.ToString();
    }

    /// <summary>
    /// Shift, Ctrl, Alt or a Windows key is held (Quick Access's own shortcut, say), which would turn typed letters into
    /// shortcuts, or Enter, whose repeats would submit the form before the password is in.
    /// </summary>
    public static bool ModifiersDown() => new[] { 0x10, 0x11, 0x12, 0x5B, 0x5C, 0x0D }.Any(KeyDown);

    public static bool KeyDown(int vk) => (GetAsyncKeyState(vk) & 0x8000) != 0;

    /// <summary>
    /// The window's app runs as administrator while Plaintext doesn't: Windows drops keys sent to it without saying so.
    /// Its token can't even be opened then, which counts as elevated too.
    /// </summary>
    public static bool Elevated(IntPtr h)
    {
        if (IsElevated(GetCurrentProcess())) return false;
        var p = OpenProcess(0x1000 /* PROCESS_QUERY_LIMITED_INFORMATION */, false, ProcessOf(h));
        if (p == IntPtr.Zero) return true;
        try { return IsElevated(p); }
        finally { CloseHandle(p); }
    }

    static bool IsElevated(IntPtr process)
    {
        if (!OpenProcessToken(process, 0x8 /* TOKEN_QUERY */, out var token)) return true;
        try { return !GetTokenInformation(token, 20 /* TokenElevation */, out var elevated, 4, out _) || elevated != 0; }
        finally { CloseHandle(token); }
    }

    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token, int cls, out int value, int size, out int returned);

    /// <summary>
    /// Press <paramref name="keys"/> in one SendInput call, so keys the person presses meanwhile can't land in the
    /// middle. False when Windows took fewer than all of them.
    /// </summary>
    public static bool Type(IReadOnlyList<Stroke> keys)
    {
        var input = new INPUT[keys.Count * 2];
        for (var i = 0; i < keys.Count; i++)
        {
            var k = keys[i];
            // A character goes as itself (KEYEVENTF_UNICODE), so the keyboard layout doesn't matter; Tab and Enter as keys.
            var down = k.Vk != 0 ? new INPUT { type = 1, vk = k.Vk } : new INPUT { type = 1, scan = k.Char, flags = 0x4 };
            input[2 * i] = down;
            input[2 * i + 1] = down with { flags = down.flags | 0x2 /* KEYEVENTF_KEYUP */ };
        }
        var sent = SendInput((uint)input.Length, input, Marshal.SizeOf<INPUT>());
        Array.Clear(input);
        return sent == input.Length;
    }

    /// <summary>INPUT with its KEYBDINPUT, as laid out on x64 (the only build).</summary>
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    struct INPUT
    {
        [FieldOffset(0)] public uint type;
        [FieldOffset(8)] public ushort vk;
        [FieldOffset(10)] public ushort scan;
        [FieldOffset(12)] public uint flags;
        [FieldOffset(16)] public uint time;
        [FieldOffset(24)] public IntPtr extra;
    }

    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);

    [StructLayout(LayoutKind.Sequential)]
    public struct BITMAPINFOHEADER
    {
        public uint biSize;
        public int biWidth, biHeight;
        public ushort biPlanes, biBitCount;
        public uint biCompression, biSizeImage;
        public int biXPelsPerMeter, biYPelsPerMeter;
        public uint biClrUsed, biClrImportant;
    }

    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr dc);
}

/// <summary>
/// The Inbox count on the taskbar button (UI.md's badge on the app icon), as an overlay icon: a white number on a
/// circle of Plaintext's green. ITaskbarList3 works for the MSIX and the portable zip alike, being the same program.
/// Windows drops the overlay whenever it makes the button again (the window back from the notification area, Explorer
/// restarted) and announces that with TaskbarButtonCreated, which <see cref="Recreated"/> answers.
/// </summary>
sealed class TaskbarBadge(IntPtr hwnd)
{
    public static readonly uint ButtonCreated = RegisterWindowMessage("TaskbarButtonCreated");

    /// <summary>Lets Explorer's TaskbarButtonCreated through to a Plaintext run as administrator, which Windows would otherwise filter out.</summary>
    public void Listen() => ChangeWindowMessageFilterEx(hwnd, ButtonCreated, 1 /* MSGFLT_ALLOW */, IntPtr.Zero);
    ITaskbarList3? list; // made on the first TaskbarButtonCreated: before it there's no button to badge
    int want, shown;

    /// <summary>Show <paramref name="count"/> (0 takes the badge off).</summary>
    public void Show(int count)
    {
        want = count;
        if (list == null || count == shown) return;
        try
        {
            var badge = Text.TaskbarBadge(count);
            var icon = badge is { } b ? Draw(b.Label) : IntPtr.Zero;
            if (badge != null && icon == IntPtr.Zero) return; // not drawn: leave what's there, the next render tries again
            try { list.SetOverlayIcon(hwnd, icon, badge?.Description); }
            finally { if (icon != IntPtr.Zero) DestroyIcon(icon); } // the taskbar keeps its own copy
            shown = count;
        }
        catch (Exception) { /* no badge this time; the next change tries again */ }
    }

    /// <summary>The button is new (and bare): badge it again, through a fresh ITaskbarList3 in case Explorer restarted.</summary>
    public void Recreated()
    {
        try
        {
            var l = (ITaskbarList3)new CTaskbarList();
            l.HrInit();
            list = l;
        }
        catch (Exception) { return; }
        shown = 0;
        Show(want);
    }

    /// <summary>The label, white on a green circle, as a small icon at the window's DPI.</summary>
    IntPtr Draw(string label)
    {
        var size = GetSystemMetricsForDpi(49 /* SM_CXSMICON */, Native.GetDpiForWindow(hwnd));
        var info = new Native.BITMAPINFOHEADER { biSize = 40, biWidth = size, biHeight = -size, biPlanes = 1, biBitCount = 32 };
        var dc = Native.CreateCompatibleDC(IntPtr.Zero);
        var color = CreateDIBSection(dc, ref info, 0, out var bits, IntPtr.Zero, 0);
        var mask = CreateBitmap(size, size, 1, 1, new byte[(size + 15) / 16 * 2 * size]); // all clear: the alpha decides
        var font = CreateFont(-(int)(size * (label.Length > 1 ? 0.62 : 0.78)), 0, 0, 0, 700 /* bold */, 0, 0, 0, 1 /* DEFAULT_CHARSET */,
            0, 0, 4 /* ANTIALIASED_QUALITY: grey edges, no ClearType colours */, 0, "Segoe UI");
        try
        {
            if (color == IntPtr.Zero || mask == IntPtr.Zero || font == IntPtr.Zero) return IntPtr.Zero;
            var oldBmp = Native.SelectObject(dc, color);
            var oldFont = Native.SelectObject(dc, font);
            SetTextColor(dc, 0xFFFFFF);
            SetBkMode(dc, 1 /* TRANSPARENT */);
            var r = new RECT { Right = size, Bottom = size };
            DrawText(dc, label, -1, ref r, 0x1 | 0x4 | 0x20 /* DT_CENTER | DT_VCENTER | DT_SINGLELINE */);
            GdiFlush();
            Native.SelectObject(dc, oldFont);
            Native.SelectObject(dc, oldBmp);

            // GDI drew the text's coverage as grey on black; the circle's coverage becomes the (straight) alpha.
            var px = new int[size * size];
            Marshal.Copy(bits, px, 0, px.Length);
            var c = size / 2.0;
            for (var y = 0; y < size; y++)
                for (var x = 0; x < size; x++)
                {
                    var i = y * size + x;
                    var alpha = Math.Clamp(c - Math.Sqrt((x + 0.5 - c) * (x + 0.5 - c) + (y + 0.5 - c) * (y + 0.5 - c)), 0, 1);
                    var text = ((px[i] >> 8) & 0xFF) / 255.0;
                    int Mix(int channel) => (int)Math.Round(channel + (255 - channel) * text);
                    px[i] = (int)Math.Round(alpha * 255) << 24 | Mix(0x1f) << 16 | Mix(0x7a) << 8 | Mix(0x4d); // UI.md's accent, #1f7a4d
                }
            Marshal.Copy(px, 0, bits, px.Length);
            var ii = new ICONINFO { fIcon = true, hbmMask = mask, hbmColor = color };
            return CreateIconIndirect(ref ii);
        }
        finally
        {
            if (font != IntPtr.Zero) Native.DeleteObject(font);
            if (mask != IntPtr.Zero) Native.DeleteObject(mask);
            if (color != IntPtr.Zero) Native.DeleteObject(color);
            Native.DeleteDC(dc);
        }
    }

    [ComImport, Guid("ea1afb91-9e28-4b86-90e9-9e9f8a5eefaf"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface ITaskbarList3
    {
        // ITaskbarList, ITaskbarList2 and ITaskbarList3 in vtable order; only HrInit and SetOverlayIcon are called.
        void HrInit();
        void AddTab(IntPtr hwnd);
        void DeleteTab(IntPtr hwnd);
        void ActivateTab(IntPtr hwnd);
        void SetActiveAlt(IntPtr hwnd);
        void MarkFullscreenWindow(IntPtr hwnd, [MarshalAs(UnmanagedType.Bool)] bool fullscreen);
        void SetProgressValue(IntPtr hwnd, ulong completed, ulong total);
        void SetProgressState(IntPtr hwnd, int flags);
        void RegisterTab(IntPtr tab, IntPtr mdi);
        void UnregisterTab(IntPtr tab);
        void SetTabOrder(IntPtr tab, IntPtr insertBefore);
        void SetTabActive(IntPtr tab, IntPtr mdi, uint reserved);
        void ThumbBarAddButtons(IntPtr hwnd, uint count, IntPtr buttons);
        void ThumbBarUpdateButtons(IntPtr hwnd, uint count, IntPtr buttons);
        void ThumbBarSetImageList(IntPtr hwnd, IntPtr images);
        void SetOverlayIcon(IntPtr hwnd, IntPtr icon, [MarshalAs(UnmanagedType.LPWStr)] string? description);
    }

    [ComImport, Guid("56fdf344-fd6d-11d0-958a-006097c9a090"), ClassInterface(ClassInterfaceType.None)]
    class CTaskbarList { }

    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    struct ICONINFO
    {
        [MarshalAs(UnmanagedType.Bool)] public bool fIcon;
        public int xHotspot, yHotspot;
        public IntPtr hbmMask, hbmColor;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll")] static extern bool ChangeWindowMessageFilterEx(IntPtr hwnd, uint msg, uint action, IntPtr info);
    [DllImport("user32.dll")] static extern int GetSystemMetricsForDpi(int index, uint dpi);
    [DllImport("user32.dll")] static extern IntPtr CreateIconIndirect(ref ICONINFO info);
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "DrawTextW")] static extern int DrawText(IntPtr dc, string text, int length, ref RECT r, uint format);
    [DllImport("gdi32.dll")] static extern IntPtr CreateDIBSection(IntPtr dc, ref Native.BITMAPINFOHEADER info, uint usage, out IntPtr bits, IntPtr section, uint offset);
    [DllImport("gdi32.dll")] static extern IntPtr CreateBitmap(int w, int h, uint planes, uint bitsPerPixel, byte[] bits);
    [DllImport("gdi32.dll", CharSet = CharSet.Unicode, EntryPoint = "CreateFontW")] static extern IntPtr CreateFont(int height, int width, int escapement, int orientation, int weight,
        uint italic, uint underline, uint strikeOut, uint charSet, uint outPrecision, uint clipPrecision, uint quality, uint pitchAndFamily, string face);
    [DllImport("gdi32.dll")] static extern uint SetTextColor(IntPtr dc, uint color);
    [DllImport("gdi32.dll")] static extern int SetBkMode(IntPtr dc, int mode);
    [DllImport("gdi32.dll")] static extern bool GdiFlush();
}

/// <summary>
/// *Send feedback…* (UI.md "Feedback"): the mail app with the email filled in. Where no app takes <c>mailto:</c>, the
/// address and details go on the clipboard instead (a plain copy: nothing in them is secret), and a toast says so.
/// </summary>
static class Feedback
{
    public static async void Send(Model model)
    {
        var v = typeof(Feedback).Assembly.GetName().Version;
        // The model as the firmware names it, which any user may read; never the PC's name.
        string device;
        try { device = Microsoft.Win32.Registry.GetValue(@"HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\BIOS", "SystemProductName", null) as string ?? ""; }
        catch (Exception) { device = ""; }
        // Windows 11 still says 10.0, with a build from 22000 on.
        var os = Environment.OSVersion.Version;
        var mail = Ffi.Feedback("Windows", $"{v?.Major}.{v?.Minor}.{v?.Build}", "", $"Windows {(os.Major == 10 && os.Build >= 22000 ? 11 : os.Major)} ({os.Major}.{os.Minor}.{os.Build})", device.Trim(),
            CultureInfo.CurrentUICulture.Name, model.Known.Select(k => k.Server).ToArray());
        var uri = new Uri(mail.Url);
        // Only a sure "nothing takes mailto:" skips the launch: a desktop mail app may not count as Available, and an
        // unpackaged build may not be able to ask at all.
        var none = false;
        try { none = await Windows.System.Launcher.QueryUriSupportAsync(uri, Windows.System.LaunchQuerySupportType.Uri) == Windows.System.LaunchQuerySupportStatus.AppNotInstalled; }
        catch (Exception) { }
        try
        {
            if (!none && await Windows.System.Launcher.LaunchUriAsync(uri)) return;
        }
        catch (Exception) { /* as with no mail app */ }
        try { new WinClipboard().Copy(mail.Text, sensitive: false); }
        catch (Exception) { model.Flash(L("No mail app opened. Write to support@borodutch.com."), asked: true, @long: true); return; }
        model.Flash(L("No mail app opened, so the address and details are copied: paste them into an email."),
 asked: true, @long: true);
    }
}
