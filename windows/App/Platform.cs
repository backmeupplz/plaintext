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
    public const int WM_WTSSESSION_CHANGE = 0x2B1, WTS_SESSION_LOCK = 0x7;

    public delegate IntPtr SubclassProc(IntPtr h, uint msg, IntPtr w, IntPtr l, IntPtr id, IntPtr data);
    [DllImport("comctl32.dll")] public static extern bool SetWindowSubclass(IntPtr h, SubclassProc proc, IntPtr id, IntPtr data);
    [DllImport("comctl32.dll")] public static extern IntPtr DefSubclassProc(IntPtr h, uint msg, IntPtr w, IntPtr l);

    public static string DeviceName => Environment.MachineName;

    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool AllowSetForegroundWindow(int pid);
    public const int ASFW_ANY = -1;

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int MessageBox(IntPtr h, string text, string caption, uint type);
    public const uint MB_ICONERROR = 0x10;
}
