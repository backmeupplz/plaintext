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
        PlaintextException => Lookup(e.Message),
        UserError => e.Message,
        _ => L("Something went wrong. Try again."),
    };

    /// <summary>Rust's network message talks about items already on this device, and there are none yet.</summary>
    public static string SetupError(Exception e, bool typedAddress = false) => e switch
    {
        not PlaintextException.Network => Error(e),
        _ when typedAddress => L("Couldn't reach that server. Check the address, and add http:// if it doesn't use https."),
        _ => L("Couldn't reach the server. Check your connection and try again."),
    };

    /// <summary>The taskbar's Inbox badge for <paramref name="count"/> entries (none at 0): what it shows, and what Narrator says.</summary>
    public static (string Label, string Description)? TaskbarBadge(int count) =>
        count <= 0 ? null : (count > 9 ? "9+" : count.ToString(CultureInfo.InvariantCulture), Lf("Inbox, {n}", ("n", count)));

    public static string Host(string server) => server.Contains("://") ? server[(server.IndexOf("://") + 3)..] : server;
    public static string AccountLabel(string server, string username) => $"{username}@{Host(server)}";

    /// <summary>The client's text can end with a CLI hint; the app has its own screens for those.</summary>
    public static string Problem(string p)
    {
        var i = p.IndexOf(" (plaintext ");
        var s = i >= 0 ? p[..i] : p;
        return s.Length == 0 ? s : Lookup(char.ToUpperInvariant(s[0]) + s[1..]);
    }

    public static string Date(ulong ms) => DateTimeOffset.FromUnixTimeMilliseconds((long)ms).LocalDateTime.ToString("g", CultureInfo.CurrentCulture);

    /// <summary>"Dec 29, 2026", from seconds since 1970.</summary>
    public static string Day(ulong seconds)
    {
        var d = DateTimeOffset.FromUnixTimeSeconds((long)seconds).LocalDateTime;
        // Another language: the system's short date, as the Linux app does.
        return Language == "en" ? d.ToString("MMM d, yyyy", CultureInfo.InvariantCulture) : d.ToString("d", CultureInfo.CurrentCulture);
    }

    /// <summary>How Windows' regional format writes 22 November 2033 as a short date, which tells the core the format of its dates (Ffi.DateShown, Ffi.DateTyped). Not the app's language.</summary>
    public static string DateSample
    {
        get
        {
            var c = (CultureInfo)CultureInfo.CurrentCulture.Clone();
            // Dates are kept by the Gregorian calendar, whatever other one the region writes (Thailand, Saudi Arabia).
            if (c.OptionalCalendars.OfType<GregorianCalendar>().FirstOrDefault() is { } g) c.DateTimeFormat.Calendar = g;
            return new DateTime(2033, 11, 22).ToString("d", c);
        }
    }

    /// <summary>A field's value as it shows: a date in the regional format.</summary>
    public static string FieldValue(FieldData f) => Ffi.DateShown(f.Kind, f.Value, DateSample);

    /// <summary>A field's name as it shows: a built-in one, kept in English, in the app's language.</summary>
    public static string FieldName(string label, string none = /* i18n */ "Field") => Lookup(label.Length == 0 ? none : label);

    /// <summary>A field's name as someone starts typing another over it, without the mark Arabic translations start with.</summary>
    public static string FieldNameTyped(string label) => FieldName(label).TrimStart('\u200F');

    /// <summary>What to keep when <paramref name="typed"/> was typed over <paramref name="label"/>: a built-in name left as it's shown stays in English.</summary>
    public static string FieldNameKept(string label, string typed) => typed.Trim() == FieldNameTyped(label).Trim() ? label : typed.Trim();

    /// <summary>The plans whose names are translated (any other shows as the server names it).</summary>
    static readonly string[] PlanNames = [/* i18n */ "Trial", /* i18n */ "Personal", /* i18n */ "Team"];

    /// <summary>"Trial, until Dec 29, 2026" or "Personal, ended Dec 29, 2026".</summary>
    public static string Plan(PlanInfo p)
    {
        var name = p.Name.Length == 0 ? p.Name : char.ToUpperInvariant(p.Name[0]) + p.Name[1..];
        if (PlanNames.Contains(name)) name = Lookup(name);
        if (p.Until is not ulong until) return name;
        return p.Lapsed ? Lf("{plan}, ended {date}", ("plan", name), ("date", Day(until))) : Lf("{plan}, until {date}", ("plan", name), ("date", Day(until)));
    }

    /// <summary>A built-in kind's name in the app's language; someone's own as they typed it.</summary>
    public static string KindName(string kind) => Ffi.OwnKind(kind) ?? Lookup(Ffi.ItemKinds().First(k => k.Id == kind).Name);

    /// <summary>Meters as this language writes them: "120 m", "1.4 km".</summary>
    public static string Distance(double meters) => meters < 999.5 ? Lf("{meters} m", ("meters", meters.ToString("0"))) : Lf("{km} km", ("km", (meters / 1000).ToString("0.#")));

    public static string Strength(byte level) => level switch { 0 => L("Weak"), 1 => L("Fair"), 2 => L("Good"), _ => L("Strong") };

    /// <summary>"123 456" for a six-digit code.</summary>
    public static string Grouped(string code) => code.Length == 6 ? code[..3] + " " + code[3..] : code;

    public static string Untitled(string title) => title.Length == 0 ? L("Untitled") : title;
    /// <summary>A vault's name as shown: the built-in vaults' names (stored in English) in the app's language.</summary>
    public static string VaultName(string name) => name switch
    {
        "" => L("Untitled vault"),
        "Personal" => L("Personal"),
        "Account" => L("Account"),
        _ => name,
    };


    public static string Size(ulong bytes) => bytes switch
    {
        < 1024 => $"{bytes} B",
        < 1024 * 1024 => $"{bytes / 1024.0:0.#} KB",
        _ => $"{bytes / (1024.0 * 1024):0.#} MB",
    };

    /// <summary>Nobody else is in it, so leaving deletes it.</summary>
    public static bool Deletes(LeaveCheck c) => c.Others is [];

    /// <summary>What leaving a vault does, as the CLI warns.</summary>
    public static string LeaveWarning(string vault, LeaveCheck c)
    {
        // A vault this PC can't open has no name here: say which one by its id.
        var s = c.Name == null ? Lf("Vault {id}.", ("id", vault)) + " " : "";
        s += c.Others switch
        {
            [] => L("Nobody else can use this vault now, so it will be deleted for good, with everything in it."),
            { } others => Lf("This takes you and your agents out of the vault. Everyone else in it keeps access: {names}.", ("names", string.Join(", ", others))),
            null => L("This takes you and your agents out of the vault. If nobody else uses it, it's deleted with everything in it."),
        };
        if (c.OwnLogin) s += " " + L("It holds the login for your Plaintext account, with your password and Secret Key. You need both to sign in on a new device, so save your Emergency Kit somewhere else first.");
        if (c.OnlyOwner) s += " " + L("You're its only owner: the others keep it, but nobody can add people to it or replace its key any more.");
        if (c.MayDelete) s += " " + L("It counts against your storage: if none of the others has room for it, it's deleted for everyone.");
        if (c.Unsent && !Deletes(c)) s += " " + L("Changes to it that haven't reached the server yet are lost.");
        return s;
    }

    /// <summary>The changes <see cref="Model.DiscardChanges"/> would drop, and what dropping them means, a line each.</summary>
    public static string UnsentText(UnsentChanges c)
    {
        var name = ("name", (object?)VaultName(c.Name));
        // Ends with a colon when the lines below list the changes.
        var listed = c.Changed.Length > 0 || c.Deleted > 0 || c.Renamed;
        var lines = new List<string>
        {
            (c.Unlisted, listed) switch
            {
                (true, true) => Lf("{name} isn't shared with you any more, so these changes on this device can't be sent:", name),
                (true, false) => Lf("{name} isn't shared with you any more, so these changes on this device can't be sent.", name),
                (false, true) => Lf("You can only read {name} now, so these changes on this device can't be sent:", name),
                (false, false) => Lf("You can only read {name} now, so these changes on this device can't be sent.", name),
            },
        };
        if (c.Changed.Length > 8) lines.Add(Lf("Added or edited: {items} and {n} more", ("items", string.Join(", ", c.Changed.Take(8))), ("n", c.Changed.Length - 8)));
        else if (c.Changed.Length > 0) lines.Add(Lf("Added or edited: {items}", ("items", string.Join(", ", c.Changed))));
        if (c.Deleted > 0) lines.Add(Lf("{n} items deleted", ("n", c.Deleted)));
        if (c.Renamed) lines.Add(L("The vault's name, description or templates changed"));
        lines.Add(c.Unlisted
            ? L("This device has the only copy of these changes, so they can't be recovered once dropped.")
            : L("Dropping them downloads the vault again from the server. Copy out anything you want to keep first."));
        return string.Join("\n", lines);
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

    /// <summary>
    /// The lines the core writes for what a save changed (core <c>Item::changes</c>, <c>history_lines</c>), which stay
    /// English for agents and the CLI: the fixed ones by lookup, the rest by the one value each takes. A line neither
    /// covers (a newer core's) shows as written. The same tables as client/src/changes.rs, which the Linux app calls
    /// through the ffi and C# can't (windows/Tests checks they match).
    /// </summary>
    public static readonly string[] ChangeLines =
    [
        /* i18n */ "Edited", /* i18n */ "Created", /* i18n */ "Oldest version kept", /* i18n */ "Title added",
        /* i18n */ "Type changed", /* i18n */ "Website changed", /* i18n */ "Websites changed", /* i18n */ "Website added",
        /* i18n */ "Website removed", /* i18n */ "Fills only on its subdomain", /* i18n */ "Fills on every subdomain of its site",
        /* i18n */ "Notes edited", /* i18n */ "Notes hidden", /* i18n */ "Notes no longer hidden", /* i18n */ "Added to Favorites",
        /* i18n */ "Removed from Favorites", /* i18n */ "Archived", /* i18n */ "Unarchived",
        /* i18n */ "Related item added", /* i18n */ "Related item removed", /* i18n */ "Related items changed",
    ];
    /// <summary>Most specific first: "{what} added" would take "3 websites added" and "Tag #x added" too.</summary>
    public static readonly string[] ChangeTemplates =
    [
        /* i18n */ "Renamed from “{title}”", /* i18n */ "{n} websites added", /* i18n */ "{n} websites removed",
        /* i18n */ "Tag #{tag} added", /* i18n */ "Tag #{tag} removed", /* i18n */ "Attachment “{name}” added",
        /* i18n */ "Attachment “{name}” removed", /* i18n */ "Passkey for {site} added", /* i18n */ "Passkey for {site} removed",
        /* i18n */ "{what} added", /* i18n */ "{what} removed", /* i18n */ "{what} changed",
    ];

    /// <summary>One line of an item's History in the app's language; <c>{what}</c> is a field's label, a built-in one translated.</summary>
    public static string Change(string line)
    {
        if (ChangeLines.Contains(line)) return Lookup(line);
        // L10n.Lf: the template comes from the table above, whose literals are marked for translation.
        return ChangeTemplate(line) switch
        {
            (var tpl, "n", var v) => L10n.Lf(tpl, ("n", ulong.TryParse(v, CultureInfo.InvariantCulture, out var n) ? n : 0)),
            (var tpl, "what", var v) => L10n.Lf(tpl, ("what", Lookup(v))),
            (var tpl, var name, var v) => L10n.Lf(tpl, (name, v)),
            null => line,
        };
    }

    /// <summary>The template <paramref name="line"/> was written from, its placeholder's name and the value in it.</summary>
    public static (string Template, string Name, string Value)? ChangeTemplate(string line)
    {
        foreach (var tpl in ChangeTemplates)
        {
            var open = tpl.IndexOf('{');
            var close = tpl.IndexOf('}');
            var (before, name, after) = (tpl[..open], tpl[(open + 1)..close], tpl[(close + 1)..]);
            if (line.Length <= before.Length + after.Length || !line.StartsWith(before, StringComparison.Ordinal) || !line.EndsWith(after, StringComparison.Ordinal)) continue;
            var v = line[before.Length..^after.Length];
            if (name == "n" && !v.All(char.IsAsciiDigit)) continue;
            return (tpl, name, v);
        }
        return null;
    }
}
