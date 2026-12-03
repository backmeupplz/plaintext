using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Security.Cryptography;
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

    public async Task<bool> Confirm(string message)
    {
        external(true);
        try
        {
            var r = await Raise(UserConsentVerifierInterop.RequestVerificationForWindowAsync(window(), message).AsTask());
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
/// The clipboard. A secret goes in with history and cloud sync off (Windows then also keeps it out of Win+V), and is
/// marked, so clearing it later leaves alone whatever the person copied since.
/// </summary>
sealed class WinClipboard : IClipboard
{
    const string Mark = "Plaintext.Secret";

    public void Copy(string text, bool sensitive)
    {
        var p = new DataPackage();
        p.SetText(text);
        if (sensitive) p.SetData(Mark, "1");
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

    public delegate IntPtr SubclassProc(IntPtr h, uint msg, IntPtr w, IntPtr l, IntPtr id, IntPtr data);
    [DllImport("comctl32.dll")] public static extern bool SetWindowSubclass(IntPtr h, SubclassProc proc, IntPtr id, IntPtr data);
    [DllImport("comctl32.dll")] public static extern IntPtr DefSubclassProc(IntPtr h, uint msg, IntPtr w, IntPtr l);

    public static string DeviceName => Environment.MachineName;

    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool AllowSetForegroundWindow(int pid);
    public const int ASFW_ANY = -1;

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int MessageBox(IntPtr h, string text, string caption, uint type);
    public const uint MB_ICONERROR = 0x10;

    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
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
}
