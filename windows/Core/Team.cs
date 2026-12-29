using System.Text.RegularExpressions;
using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>
/// Taking someone out of the team, then out of the vaults you own that list them (each gets a new key), as the web
/// app's Remove does. What's still to do survives a failed try: the team doesn't remove them twice, and each vault
/// goes once, so trying again carries on where it stopped.
/// </summary>
internal sealed class TeamRemoval(string username, (string Id, string Name)[] vaults, Func<Task> remove, Func<string, Task> revoke)
{
    public bool Removed { get; private set; }
    /// <summary>The vaults they're still in, first to go first.</summary>
    public List<(string Id, string Name)> Vaults { get; } = [.. vaults];
    public string Names => string.Join(", ", Vaults.Select(v => v.Name));

    /// <summary>What to say once it's done. A vault that fails ends it with a <see cref="UserError"/> naming the ones left.</summary>
    public async Task<string> Run(bool alsoVaults)
    {
        if (!Removed)
        {
            // Out already (they left, or another device removed them): the vaults are what's left.
            try { await remove(); }
            catch (PlaintextException e) when (Regex.IsMatch(e.Message, "aren.t in the team")) { }
            Removed = true;
        }
        if (!alsoVaults || Vaults.Count == 0) return Lf("{name} is out of your team.", ("name", username));
        try
        {
            while (Vaults.Count > 0)
            {
                await revoke(Vaults[0].Id);
                Vaults.RemoveAt(0);
            }
        }
        catch (Exception e) { throw new UserError(Lf("{name} is out of your team, but still in {vaults}: {error}", ("name", username), ("vaults", Names), ("error", Text.Error(e)))); }
        return Lf("{name} is out of your team and its vaults.", ("name", username));
    }
}

internal static partial class Text
{
    /// <summary><see cref="Day"/>, for a day a server sent that may be past what .NET holds.</summary>
    public static string DayOr(ulong seconds)
    {
        var beyond = L("a day this PC can't show");
        if (seconds > 253_402_300_799) return beyond; // past 9999, and past long's range
        try { return Day(seconds); }
        catch (ArgumentOutOfRangeException) { return beyond; } // the last hours of 9999, in a time zone east of UTC
    }

    /// <summary>"3 seats paid for (4 asked for)".</summary>
    public static string Seats(TeamInfo t) => Lf("{n} seats paid for", ("n", t.Seats)) + (t.Asked != t.Seats ? " " + Lf("({count} asked for)", ("count", t.Asked)) : "");

    /// <summary>What an invite link nobody has used gives, in a line: until when it works, a seat in <paramref name="team"/>, and the vaults.</summary>
    public static string OpenLink(OpenLink l, string? team)
    {
        var s = string.Join(" · ", new[]
        {
            Lf("until {date}", ("date", DayOr(l.Expires))),
            l.Team && team != null ? Lf("a seat in {team}", ("team", team)) : null,
            l.Vaults.Length > 0 ? string.Join(", ", l.Vaults.Select(VaultName)) : null,
        }.Where(x => x != null));
        return s[..1].ToUpper(System.Globalization.CultureInfo.GetCultureInfo(L10n.Language)) + s[1..];
    }

    /// <summary>
    /// Who someone on the People page is, in a line: on their own page (<paramref name="full"/>) with where they stand,
    /// which the list's headings say, and in the list with how many vaults they're in.
    /// </summary>
    public static string Person(PersonRow p, bool full)
    {
        var (m, n) = (p.Member, p.Vaults.Count(v => v.Role != null));
        var s = string.Join(" · ", new[]
        {
            p.IsAgent ? Lf("agent of {name}", ("name", p.Owner)) : null,
            p.Admin ? L("admin") : null,
            full && p.Disabled ? L("disabled") : null,
            full && p.Group == PersonGroup.Invited ? L("Invited") : null,
            full && m != null ? Lf("joined {date}", ("date", DayOr(m.Joined))) : null,
            m == null ? null : m.LastActive is ulong l ? Lf("last signed in {date}", ("date", DayOr(l))) : L("never signed in"),
            m is { Covered: false } ? L("No seat") : null,
            !full && !p.IsAgent && n > 0 ? Lf("{n} vaults", ("n", n)) : null,
        }.Where(x => x != null));
        return s.Length == 0 ? s : s[..1].ToUpper(System.Globalization.CultureInfo.GetCultureInfo(L10n.Language)) + s[1..];
    }
}
