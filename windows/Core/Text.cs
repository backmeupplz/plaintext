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
}
