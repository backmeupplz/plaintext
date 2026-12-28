using System.Diagnostics;
using Windows.Networking.Connectivity;

namespace Plaintext;

/// <summary>
/// Newer versions of the portable zip, which nothing else updates (the Store and an MSIX's installer do theirs). Four
/// times a day it reads the version in our Scoop bucket. Installed with Scoop, the new version is then downloaded and
/// checked by Scoop itself, and the person is asked to restart: Plaintext quits, Scoop puts the new version in, and it
/// opens again. Unpacked by hand, the person is told where to download it. Chocolatey's is left to Chocolatey, which gets
/// new versions later and needs an administrator.
/// </summary>
sealed class Updater
{
    const string Manifest = "https://raw.githubusercontent.com/backmeupplz/scoop-bucket/HEAD/bucket/plaintext-desktop.json";
    const string Releases = "https://git.borodutch.com/backmeupplz/plaintext/releases/latest";

    /// <summary>This copy can say when a newer version is out.</summary>
    public static readonly bool Supported = !Passkeys.Packaged() && !AppContext.BaseDirectory.Contains(@"\chocolatey\", StringComparison.OrdinalIgnoreCase);
    /// <summary>The person's Scoop folder, when Scoop installed this copy.</summary>
    static readonly string? scoop = Upgrade.ScoopRoot(AppContext.BaseDirectory);
    public static bool Installs => scoop != null;

    readonly MainWindow window;
    bool looking;

    /// <summary>The newer version there is, downloaded when <see cref="Installs"/>.</summary>
    public string? Version { get; private set; }

    /// <summary>What the sidebar's and Settings' button says.</summary>
    public static string Action => Installs ? L("Restart to update") : L("Download the update");

    public Updater(MainWindow window)
    {
        this.window = window;
        if (Supported) _ = Watch();
    }

    async Task Watch()
    {
        // Not while Plaintext is still opening.
        await Task.Delay(TimeSpan.FromSeconds(20));
        while (true)
        {
            await Look();
            await Task.Delay(TimeSpan.FromHours(6));
        }
    }

    public async Task Look()
    {
        if (looking || !window.Model.Store.LookForUpdates) return;
        looking = true;
        try
        {
            using var http = new HttpClient { Timeout = TimeSpan.FromSeconds(30), MaxResponseContentBufferSize = 1 << 16 };
            if (Upgrade.Newer(await http.GetStringAsync(Manifest), Version ?? Upgrade.Version) is not { } version) return;
            if (Installs)
            {
                // About 100 MB: not over a phone's connection, say.
                if (NetworkInformation.GetInternetConnectionProfile()?.GetConnectionCost().NetworkCostType is NetworkCostType.Fixed or NetworkCostType.Variable) return;
                // Scoop says what it downloaded: the version installed already, when its copy of the bucket is behind.
                await Scoop("update");
                if (!(await Scoop("download", Upgrade.ScoopApp)).Contains($"({version}) was downloaded")) return;
            }
            if (!window.Model.Store.LookForUpdates) return; // turned off meanwhile
            Version = version;
            window.Model.Notify();
            window.Notify(Action, Lf("Plaintext {version} is ready", ("version", version)), window.Raise);
        }
        catch (Exception) { /* offline, or no such program: it looks again later */ }
        finally { looking = false; }
    }

    /// <summary>The button: restart into the new version, or its download page.</summary>
    public void Act()
    {
        if (Version is not { } version) return;
        if (scoop == null) _ = Windows.System.Launcher.LaunchUriAsync(new Uri(Releases));
        else window.Quit(() =>
        {
            // In a window of its own, as it takes a while: a console program gets one, as this app has none.
            var start = PowerShell("-Command", Upgrade.ScoopUpdate(scoop, version, Environment.ProcessId));
            using var p = Process.Start(start);
        });
    }

    /// <summary>What Scoop says to a command, run out of sight.</summary>
    static async Task<string> Scoop(params string[] args)
    {
        var start = PowerShell(["-File", Upgrade.ScoopScript(scoop!), .. args]);
        start.CreateNoWindow = start.RedirectStandardOutput = true;
        // It pulls every bucket the person has: one that wants a sign-in fails instead of asking, unseen.
        start.Environment["GIT_TERMINAL_PROMPT"] = "0";
        start.Environment["GCM_INTERACTIVE"] = "never";
        using var p = Process.Start(start)!;
        using var limit = new CancellationTokenSource(TimeSpan.FromMinutes(30));
        try { return await p.StandardOutput.ReadToEndAsync(limit.Token); }
        catch (OperationCanceledException) { p.Kill(entireProcessTree: true); throw; }
    }

    static ProcessStartInfo PowerShell(params string[] args)
    {
        // Windows' own, by its full path. Not started in the app's folder, which Scoop couldn't replace then.
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe")) { WorkingDirectory = scoop!, UseShellExecute = false };
        foreach (var a in (string[])["-NoProfile", "-ExecutionPolicy", "Bypass", .. args]) start.ArgumentList.Add(a);
        return start;
    }
}
