using System.Security.Cryptography;
using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace Plaintext;

public partial class App : Application
{
    Window? window;
    static Mutex? folderLock; // held for the app's lifetime by the UI thread that took it

    public App()
    {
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
        // One Plaintext per data folder: two would each write back their own copy of plaintext.json and drop what the
        // other stored (a new account's Secret Key, say). Started again, it brings the open window to the front instead.
        var key = "Plaintext-" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(Path.TrimEndingDirectorySeparator(MainWindow.DataDir).ToLowerInvariant())))[..32];
        var instance = AppInstance.FindOrRegisterForKey(key);
        if (!instance.IsCurrent)
        {
            Native.AllowSetForegroundWindow(Native.ASFW_ANY);
            await instance.RedirectActivationToAsync(AppInstance.GetCurrent().GetActivatedEventArgs());
            Exit();
            return;
        }
        // That key only finds this same app: the installed MSIX and each folder the zip was unpacked to are different
        // apps to Windows, so a mutex named after the folder catches them too.
        bool owned;
        try
        {
            folderLock = new Mutex(false, @"Local\" + key);
            owned = folderLock.WaitOne(0);
        }
        catch (AbandonedMutexException) { owned = true; } // the other copy ended without letting go
        catch (UnauthorizedAccessException) { owned = false; } // the other copy runs as administrator
        if (!owned)
        {
            Native.MessageBox(IntPtr.Zero, "Plaintext is already open in another copy of the app on this PC, with the same data. Close that one, then start Plaintext again.", "Plaintext", Native.MB_ICONERROR);
            Exit();
            return;
        }
        try { Native.WerAddExcludedApplication(Path.GetFileName(Environment.ProcessPath!), false); } catch (Exception) { /* reported as before */ }
        MainWindow w;
        try { w = new MainWindow(); }
        catch (Exception e)
        {
            // Most likely the settings file, held by another app past Store's retries: say so rather than vanish.
            Native.MessageBox(IntPtr.Zero, $"Plaintext couldn't start: {e.Message}\n\nIf a backup, sync or antivirus tool is using Plaintext's files in {MainWindow.DataDir}, wait a moment and start Plaintext again.", "Plaintext", Native.MB_ICONERROR);
            Exit();
            return;
        }
        window = w;
        // A settings write nothing else caught (a full disk, say) goes on the banner instead of closing the app. Anything
        // else still ends it, rather than leave the window in a state nothing expected (a lock cut short, say). Only
        // synchronous event handlers (Settings' lists and switches) reach this: an async void one ends the process before
        // it, so async work goes through Model.Act, which catches its own errors.
        UnhandledException += (_, e) =>
        {
            if (e.Exception is not (IOException or UnauthorizedAccessException)) return;
            e.Handled = true;
            w.Model.Show(new UserError("Plaintext couldn't save its settings. Check that the disk has free space, then try again."));
        };
        instance.Activated += (_, _) => w.DispatcherQueue.TryEnqueue(w.Raise);
        // Started by Windows for a passkey: the window shows only if the operation needs it.
        var forPasskey = Environment.GetCommandLineArgs().Contains("-PluginActivated");
        Passkeys.Start(w, forPasskey);
        if (!forPasskey) w.Activate();
    }
}
