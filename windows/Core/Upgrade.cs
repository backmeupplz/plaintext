using System.Text.Json;

namespace Plaintext;

/// <summary>A newer version of the portable zip: which one is out and whether Scoop installed this one, and, started after an update while the older version still runs, which running copy that is, from its tray windows' titles.</summary>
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

    /// <summary>What Scoop calls the app (packaging/scoop).</summary>
    public const string ScoopApp = "plaintext-desktop";

    /// <summary>The person's Scoop folder when Scoop installed the app in <paramref name="dir"/> (<c>…\scoop\apps\plaintext-desktop\current</c>), else null. An app installed for everyone (<c>scoop install --global</c>) has no Scoop beside it, and needs an administrator. Nor is it one the person holds at its version (<c>scoop hold</c>), or that Scoop keeps no <c>current</c> folder for (<c>no_junction</c>).</summary>
    public static string? ScoopRoot(string dir)
    {
        var app = new DirectoryInfo(Path.TrimEndingDirectorySeparator(dir)).Parent;
        if (app is not { Name: ScoopApp, Parent: { Name: "apps", Parent: { } root } }) return null;
        var current = Path.Combine(app.FullName, "current");
        return File.Exists(ScoopScript(root.FullName)) && File.Exists(Path.Combine(current, "Plaintext.exe")) && !new[] { "scoop-install.json", "install.json" }.Any(f => Held(Path.Combine(current, f))) ? root.FullName : null;

        static bool Held(string file)
        {
            try { return JsonDocument.Parse(File.ReadAllText(file)).RootElement.TryGetProperty("hold", out var h) && h.ValueKind == JsonValueKind.True; }
            catch (Exception) { return false; } // not there, or not Scoop's
        }
    }

    /// <summary>Where <paramref name="exe"/> stays through updates: Scoop's <c>current</c> folder, for one started from a version's own.</summary>
    public static string Lasting(string exe)
    {
        var app = Directory.GetParent(exe)?.Parent;
        if (app is not { Name: ScoopApp, Parent.Name: "apps" }) return exe;
        var current = Path.Combine(app.FullName, "current", Path.GetFileName(exe));
        return File.Exists(current) ? current : exe;
    }

    public static string ScoopScript(string root) => Path.Combine(root, "apps", "scoop", "current", "bin", "scoop.ps1");

    /// <summary>The version <paramref name="manifest"/> (Scoop's, of the app) has, when that's newer than <paramref name="mine"/>.</summary>
    public static string? Newer(string manifest, string mine)
    {
        try
        {
            using var doc = JsonDocument.Parse(manifest);
            var v = System.Version.Parse(doc.RootElement.GetProperty("version").GetString()!);
            return v.Build >= 0 && v > System.Version.Parse(mine) ? v.ToString(3) : null;
        }
        catch (Exception) { return null; } // not a manifest
    }

    /// <summary>
    /// What Windows PowerShell runs once Plaintext (<paramref name="pid"/>) has quit: Scoop puts version <paramref name="version"/>
    /// in, and Plaintext opens again. Its window stays when that didn't work, with what Scoop said.
    /// </summary>
    public static string ScoopUpdate(string root, string version, int pid)
    {
        var exe = Path.Combine(root, "apps", ScoopApp, "current", "Plaintext.exe");
        // A missing file's version counts as older. Scoop refuses while it sees the old one running: three tries. It throws when a download fails.
        var older = $"[version](Get-Item {Quoted(exe)} -ErrorAction SilentlyContinue).VersionInfo.FileVersion -lt [version]'{version}'";
        return $"Wait-Process -Id {pid} -Timeout 60 -ErrorAction SilentlyContinue; "
            + $"for ($i = 0; $i -lt 3 -and ({older}); $i++) {{ if ($i) {{ Start-Sleep 5 }}; try {{ & {Quoted(ScoopScript(root))} update {ScoopApp} }} catch {{ Write-Host $_ }} }}; "
            + $"if (!(Test-Path {Quoted(exe)})) {{ Read-Host 'Scoop could not finish. To install Plaintext again, run: scoop install {ScoopApp}. Press Enter to close'; exit }}; "
            + $"if ({older}) {{ Read-Host 'Plaintext was not updated. Press Enter to open it' }}; Start-Process {Quoted(exe)}";

        // PowerShell ends a quoted text at the typographic quotes too.
        static string Quoted(string s) => $"'{string.Concat(s.Select(c => c is '\'' or '\u2018' or '\u2019' or '\u201a' or '\u201b' ? $"{c}{c}" : $"{c}"))}'";
    }
}
