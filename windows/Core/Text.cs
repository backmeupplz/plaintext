global using Ffi = uniffi.plaintext_ffi.PlaintextFfiMethods;
using System.Globalization;
using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>An error worded for people, raised by the app itself.</summary>
internal sealed class UserError(string message) : Exception(message);

/// <summary>The words the app shows, shared by every screen (and worded as the Android and Apple apps word them).</summary>
internal static partial class Text
{
    /// <summary>The sentence to show: written in Rust, so every app says the same.</summary>
    public static string Error(Exception e) => e switch
    {
        PlaintextException or UserError => e.Message,
        _ => "Something went wrong. Try again.",
    };

    /// <summary>Rust's network message talks about items already on this device, and there are none yet.</summary>
    public static string SetupError(Exception e, bool typedAddress = false) => e switch
    {
        not PlaintextException.Network => Error(e),
        _ when typedAddress => "Couldn't reach that server. Check the address, and add http:// if it doesn't use https.",
        _ => "Couldn't reach the server. Check your connection and try again.",
    };

    /// <summary>The taskbar's Inbox badge for <paramref name="count"/> entries (none at 0): what it shows, and what Narrator says.</summary>
    public static (string Label, string Description)? TaskbarBadge(int count) =>
        count <= 0 ? null : (count > 9 ? "9+" : count.ToString(CultureInfo.InvariantCulture), $"Inbox, {count}");

    public static string Host(string server) => server.Contains("://") ? server[(server.IndexOf("://") + 3)..] : server;
    public static string AccountLabel(string server, string username) => $"{username}@{Host(server)}";

    /// <summary>The client's text can end with a CLI hint; the app has its own screens for those.</summary>
    public static string Problem(string p)
    {
        var i = p.IndexOf(" (plaintext ");
        var s = i >= 0 ? p[..i] : p;
        return s.Length == 0 ? s : char.ToUpperInvariant(s[0]) + s[1..];
    }

    public static string Date(ulong ms) => DateTimeOffset.FromUnixTimeMilliseconds((long)ms).LocalDateTime.ToString("g", CultureInfo.CurrentCulture);

    /// <summary>"Dec 29, 2026", from seconds since 1970.</summary>
    public static string Day(ulong seconds) => DateTimeOffset.FromUnixTimeSeconds((long)seconds).LocalDateTime.ToString("MMM d, yyyy", CultureInfo.InvariantCulture);

    /// <summary>"Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026".</summary>
    public static string Plan(PlanInfo p)
    {
        var name = p.Name.Length == 0 ? p.Name : char.ToUpperInvariant(p.Name[0]) + p.Name[1..];
        return p.Until is ulong until ? $"{name}, {(p.Lapsed ? "ended" : "until")} {Day(until)}" : name;
    }

    public static string KindName(string kind) =>
        Ffi.ItemKinds().FirstOrDefault(k => k.Id == kind)?.Name ?? (kind.Length == 0 ? kind : char.ToUpperInvariant(kind[0]) + kind[1..].Replace('_', ' '));

    /// <summary>Field kinds whose values are secrets: dots until revealed, copied as sensitive.</summary>
    public static bool Concealed(string kind) => kind is "concealed" or "ssh_key";

    public static string Strength(byte level) => level switch { 0 => "Weak", 1 => "Fair", 2 => "Good", _ => "Strong" };

    /// <summary>"123 456" for a six-digit code.</summary>
    public static string Grouped(string code) => code.Length == 6 ? code[..3] + " " + code[3..] : code;

    public static string Untitled(string title) => title.Length == 0 ? "Untitled" : title;
    public static string VaultName(string name) => name.Length == 0 ? "Untitled vault" : name;

    /// <summary>"1 item", "3 items".</summary>
    public static string Count(long n, string one, string many) => $"{n} {(n == 1 ? one : many)}";

    public static string Size(ulong bytes) => bytes switch
    {
        < 1024 => $"{bytes} B",
        < 1024 * 1024 => $"{bytes / 1024.0:0.#} KB",
        _ => $"{bytes / (1024.0 * 1024):0.#} MB",
    };

    /// <summary>What leaving a vault does, as the CLI warns.</summary>
    public static string LeaveWarning(string vault, LeaveCheck c)
    {
        // A vault this PC can't open has no name here: say which one by its id.
        var s = c.Name == null ? $"Vault {vault}. " : "";
        s += "This takes you and your agents out of the vault. If nobody else uses it, it's deleted with everything in it.";
        if (c.OnlyOwner) s += " You're its only owner: the others keep it, but nobody can add people to it or replace its key any more.";
        if (c.MayDelete) s += " It counts against your storage: if none of the others has room for it, it's deleted for everyone.";
        if (c.Unsent) s += " Changes to it that haven't reached the server yet are lost.";
        return s;
    }

    /// <summary>
    /// An attachment's name as a Windows file name: no path or stream separators (it comes from whoever shares the
    /// vault), no device name, no trailing dot or space, and short enough for the folder it goes in. Keeps the extension.
    /// </summary>
    public static string FileName(string name)
    {
        // Bidirectional controls go too: they'd show "invoice\u202Efdp.exe" as "invoiceexe.pdf".
        var s = new string([.. name.Where(c => c is not ('\u200E' or '\u200F' or (>= '\u202A' and <= '\u202E') or (>= '\u2066' and <= '\u2069')))
            .Select(c => c < 32 || "<>:\"/\\|?*".Contains(c) ? '_' : c)]).Trim().TrimEnd('.', ' ');
        if (s.Length == 0) s = "attachment";
        var dot = s.LastIndexOf('.');
        var (stem, ext) = dot > 0 && s.Length - dot <= 17 ? (s[..dot], s[dot..]) : (s, "");
        // CON, NUL, COM1… name devices, also with an extension.
        if (System.Text.RegularExpressions.Regex.IsMatch(stem.Split('.')[0].TrimEnd(' '), @"^(CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(COM|LPT)[0-9¹²³])$", System.Text.RegularExpressions.RegexOptions.IgnoreCase))
            stem = "_" + stem;
        // ponytail: 100 characters; the folder is short, so the whole path stays under Windows' 260.
        if (stem.Length + ext.Length > 100) stem = stem[..(100 - ext.Length)];
        if (char.IsHighSurrogate(stem[^1])) stem = stem[..^1];
        stem = stem.TrimEnd('.', ' ');
        return (stem.Length == 0 ? "attachment" : stem) + ext;
    }
}
