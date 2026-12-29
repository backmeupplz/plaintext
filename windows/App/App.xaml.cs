using System.Security.Cryptography;
using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace Plaintext;

public partial class App : Application
{
    Window? window;
    static Mutex? folderLock; // held for the app's lifetime by the UI thread that took it
    /// <summary>Names the data folder: what one Plaintext per folder goes by.</summary>
    public static readonly string Key = "Plaintext-" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(Path.TrimEndingDirectorySeparator(MainWindow.DataDir).ToLowerInvariant())))[..32];

    public App()
    {
        // The language before any text or window: Settings → Language (PLAINTEXT_LANG overrides it, for screenshots), else
        // Windows' languages in the order the person put them.
        var chosen = Environment.GetEnvironmentVariable("PLAINTEXT_LANG") ?? Store.ReadLanguage(MainWindow.DataDir);
        string[] system;
        try { system = [.. Windows.System.UserProfile.GlobalizationPreferences.Languages]; }
        catch (Exception) { system = [System.Globalization.CultureInfo.CurrentUICulture.Name]; }
        L10n.Init(chosen, system);
        Ffi.SetLanguage(L10n.Language);
        InitializeComponent();
        // PLAINTEXT_THEME=light|dark overrides Windows' app mode (dialogs and menus included), to check both themes without changing Windows.
        switch (Environment.GetEnvironmentVariable("PLAINTEXT_THEME"))
        {
            case "dark": RequestedTheme = ApplicationTheme.Dark; break;
            case "light": RequestedTheme = ApplicationTheme.Light; break;
        }
    }

    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        await Upgrade.Offer(Key);
        var atLogin = Startup.Started(AppInstance.GetCurrent().GetActivatedEventArgs());
        // One Plaintext per data folder: two would each write back their own copy of plaintext.json and drop what the
        // other stored (a new account's Secret Key, say). Started again, it brings the open window to the front instead.
        var instance = AppInstance.FindOrRegisterForKey(Key);
        if (!instance.IsCurrent)
        {
            // Started by the person before Windows got to it: that one stays as it is.
            if (atLogin) { Exit(); return; }
            Native.AllowSetForegroundWindow(Native.ASFW_ANY);
            await instance.RedirectActivationToAsync(AppInstance.GetCurrent().GetActivatedEventArgs());
            Exit();
            return;
        }
        // That key only finds this same app: the installed MSIX and each folder the zip was unpacked to are different
        // apps to Windows, so a mutex named after the folder catches them too. The open one comes to the front here as
        // well, but it can't be handed a link.
        bool owned;
        try
        {
            folderLock = new Mutex(false, @"Local\" + Key);
            owned = folderLock.WaitOne(0);
        }
        catch (AbandonedMutexException) { owned = true; } // the other copy ended without letting go
        catch (UnauthorizedAccessException) { owned = false; } // the other copy runs as administrator
        if (!owned)
        {
            if (atLogin) { Exit(); return; }
            if (LinkIn(AppInstance.GetCurrent().GetActivatedEventArgs()) != null || !Upgrade.Raise(Key)) Native.MessageBox(IntPtr.Zero, L("Plaintext is already open in another copy of the app on this PC, with the same data. Close that one, then start Plaintext again."), "Plaintext", Native.MB_ICONERROR | Native.MessageBoxRtl);
            Exit();
            return;
        }
        Native.NoCrashReports();
        MainWindow w;
        try { w = new MainWindow(); }
        catch (Exception e)
        {
            // Most likely the settings file, held by another app past Store's retries: say so rather than vanish.
            Native.MessageBox(IntPtr.Zero, Lf("Plaintext couldn't start: {error}\n\nIf a backup, sync or antivirus tool is using Plaintext's files in {folder}, wait a moment and start Plaintext again.", ("error", e.Message), ("folder", MainWindow.DataDir)), "Plaintext", Native.MB_ICONERROR | Native.MessageBoxRtl);
            Exit();
            return;
        }
        window = w;
        RegisterLinks();
        Startup.Watch(w);
        // A settings write nothing else caught (a full disk, say) goes on the banner instead of closing the app. Anything
        // else still ends it, rather than leave the window in a state nothing expected (a lock cut short, say). Only
        // synchronous event handlers (Settings' lists and switches) reach this: an async void one ends the process before
        // it, so async work goes through Model.Act, which catches its own errors.
        UnhandledException += (_, e) =>
        {
            if (e.Exception is not (IOException or UnauthorizedAccessException)) return;
            e.Handled = true;
            w.Model.Show(new UserError(L("Plaintext couldn't save its settings. Check that the disk has free space, then try again."))
);
        };
        instance.Activated += (_, e) =>
        {
            var link = LinkIn(e);
            w.DispatcherQueue.TryEnqueue(() => { w.Raise(); if (link != null) w.OpenLink(link); });
        };
        // Started by Windows for a passkey: the window shows only if the operation needs it.
        var forPasskey = Passkeys.Packaged() && Environment.GetCommandLineArgs().Contains("-PluginActivated");
        Passkeys.Start(w, forPasskey);
        if (!forPasskey && !atLogin) w.Activate();
        if (LinkIn(AppInstance.GetCurrent().GetActivatedEventArgs()) is { } first) w.OpenLink(first);
    }

    /// <summary>The item link or one-time code link the app was started with: Windows hands it to the MSIX as a link, and to the portable zip as an argument (<see cref="RegisterLinks"/>).</summary>
    static string? LinkIn(AppActivationArguments? a)
    {
        try
        {
            return a?.Data switch
            {
                Windows.ApplicationModel.Activation.IProtocolActivatedEventArgs p => p.Uri.OriginalString,
                Windows.ApplicationModel.Activation.ILaunchActivatedEventArgs l => Model.LinkIn(l.Arguments ?? ""),
                _ => null,
            };
        }
        catch (Exception) { return "plaintext:"; } // not even an address: said like any other that isn't an item link
    }

    /// <summary>
    /// plaintext:// links open this copy of the portable zip, for this Windows user. For one-time codes' otpauth:// it's only
    /// listed among the apps Windows offers, so another authenticator keeps its links (DESIGN "One-time code links"). The
    /// MSIX's manifest says both itself.
    /// </summary>
    static void RegisterLinks()
    {
        if (Passkeys.Packaged()) return;
        try
        {
            Opens("plaintext");
            Opens("Plaintext.otpauth");
            using var app = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(@"Software\Plaintext\Capabilities");
            app.SetValue("ApplicationName", "Plaintext");
            app.SetValue("ApplicationDescription", "Plaintext password manager");
            using var links = app.CreateSubKey("UrlAssociations");
            using var apps = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(@"Software\RegisteredApplications");
            apps.SetValue("Plaintext", @"Software\Plaintext\Capabilities");
            // An authenticator that put its command on the protocol itself isn't on Windows' list, and Windows would open the
            // listed one instead of it, without asking.
            using var other = Microsoft.Win32.Registry.ClassesRoot.OpenSubKey(@"otpauth\shell\open\command");
            var listed = links.GetValue("otpauth") != null;
            if (listed == (other == null)) return;
            if (other != null) links.DeleteValue("otpauth");
            else
            {
                links.SetValue("otpauth", "Plaintext.otpauth");
                // Windows offers apps only for a protocol it knows. A command here would make this one the default.
                using var scheme = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(@"Software\Classes\otpauth");
                scheme.SetValue("URL Protocol", "");
            }
            Native.SHChangeNotify(Native.SHCNE_ASSOCCHANGED, 0, 0, 0); // for the browsers already running
        }
        catch (Exception) { /* a policy-locked key: links then just don't open here */ }

        static void Opens(string name)
        {
            using var scheme = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(@"Software\Classes\" + name);
            using var open = scheme.CreateSubKey(@"shell\open\command");
            var command = $"\"{Environment.ProcessPath}\" \"%1\"";
            if (open.GetValue(null) as string == command) return;
            scheme.SetValue(null, "URL:Plaintext");
            scheme.SetValue("URL Protocol", "");
            open.SetValue(null, command);
        }
    }
}
