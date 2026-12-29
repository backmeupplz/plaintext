using Microsoft.Win32;
using Microsoft.Windows.AppLifecycle;
using Windows.ApplicationModel;

namespace Plaintext;

/// <summary>
/// Settings' Start at login: Plaintext then starts in the notification area, locked, with no window. The MSIX has a
/// startup task in its manifest; the portable zip is on this Windows user's Run list. Either can also be turned off in
/// Task Manager or Windows Settings, so what's shown is what Windows says.
/// </summary>
static class Startup
{
    const string TaskId = "PlaintextAtLogin", Argument = "-AtLogin", Name = "Plaintext";
    const string Run = @"Software\Microsoft\Windows\CurrentVersion\Run";
    /// <summary>Where Task Manager and Windows Settings note what they turned off: an odd first byte.</summary>
    const string Approved = @"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    public static bool On { get; private set; }
    /// <summary>An administrator decides, or this copy can't.</summary>
    public static bool Fixed { get; private set; }
    /// <summary>Turned off in Windows, which lets only the person turn it on again, there.</summary>
    public static bool OffInWindows { get; private set; }

    /// <summary>Windows started this process as the person signed in.</summary>
    public static bool Started(AppActivationArguments? a) => a?.Kind == ExtendedActivationKind.StartupTask || Environment.GetCommandLineArgs().Contains(Argument);

    /// <summary>What Windows says now, on the page once it's known.</summary>
    public static async Task Read()
    {
        var before = (On, Fixed, OffInWindows);
        try
        {
            if (Passkeys.Packaged()) Take((await StartupTask.GetAsync(TaskId)).State);
            else
            {
                using var run = Registry.CurrentUser.OpenSubKey(Run);
                using var approved = Registry.CurrentUser.OpenSubKey(Approved);
                On = run?.GetValue(Name) is string && !(approved?.GetValue(Name) is byte[] { Length: > 0 } b && b[0] % 2 == 1);
            }
        }
        catch (Exception) { (On, Fixed) = (false, true); }
        if (before != (On, Fixed, OffInWindows)) MainWindow.Instance.Model.Notify();
    }

    static void Take(StartupTaskState s) => (On, Fixed, OffInWindows) = (s is StartupTaskState.Enabled or StartupTaskState.EnabledByPolicy, s is StartupTaskState.EnabledByPolicy or StartupTaskState.DisabledByPolicy, s == StartupTaskState.DisabledByUser);

    public static async Task Set(bool on)
    {
        if (Passkeys.Packaged())
        {
            var task = await StartupTask.GetAsync(TaskId);
            if (on) await task.RequestEnableAsync(); else task.Disable();
        }
        else
        {
            using var run = Registry.CurrentUser.CreateSubKey(Run);
            if (on) run.SetValue(Name, Command); else run.DeleteValue(Name, throwOnMissingValue: false);
            using var approved = Registry.CurrentUser.OpenSubKey(Approved, writable: true);
            approved?.DeleteValue(Name, throwOnMissingValue: false);
        }
        await Read();
    }

    static string Command => $"\"{Upgrade.Lasting(Environment.ProcessPath!)}\" {Argument}";

    public static void Watch(MainWindow w)
    {
        _ = Read();
        // Back from Windows Settings, say.
        w.Activated += (_, e) => { if (e.WindowActivationState != Microsoft.UI.Xaml.WindowActivationState.Deactivated) _ = Read(); };
        if (Passkeys.Packaged()) return;
        // The portable zip opened from another folder (a newer one, say) starts from there next time, as its links open there (App.RegisterLinks).
        try
        {
            using var run = Registry.CurrentUser.OpenSubKey(Run, writable: true);
            if (run?.GetValue(Name) is string s && s != Command) run.SetValue(Name, Command);
        }
        catch (Exception) { /* a policy-locked key: it stays as it is */ }
    }
}
