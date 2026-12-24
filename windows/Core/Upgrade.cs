namespace Plaintext;

/// <summary>Started after an update while the older version still runs: which running copy that is, from its tray windows' titles.</summary>
static partial class Upgrade
{
    /// <summary>This version, as the csproj has it.</summary>
    public static readonly string Version = typeof(Upgrade).Assembly.GetName().Version!.ToString(3);

    /// <summary>What a running app's hidden tray window is called: its data folder's key and its version, for a newer one to read.</summary>
    public static string WindowTitle(string key, string version) => $"{key} {version}";

    /// <summary>
    /// The window among <paramref name="titles"/> of the copy that has the data folder <paramref name="key"/>, which some
    /// copy does, and whether it's older than <paramref name="mine"/>. 0.1.17 and earlier call it just "Plaintext", so
    /// with several of those running there's no telling (-1).
    /// </summary>
    public static (int Index, bool Older) Pick(IReadOnlyList<string> titles, string key, string mine)
    {
        for (var i = 0; i < titles.Count; i++)
            if (titles[i].StartsWith(key + " ", StringComparison.Ordinal))
                return (i, System.Version.TryParse(titles[i][(key.Length + 1)..], out var v) && v < System.Version.Parse(mine));
        var old = Enumerable.Range(0, titles.Count).Where(i => titles[i] == "Plaintext").ToArray();
        return old.Length == 1 ? (old[0], true) : (-1, false);
    }
}
