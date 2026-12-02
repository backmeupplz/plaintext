using System.Security.Cryptography;
using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace Plaintext;

public partial class App : Application
{
    Window? window;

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
        var w = new MainWindow();
        window = w;
        instance.Activated += (_, _) => w.DispatcherQueue.TryEnqueue(w.Raise);
        w.Activate();
    }
}
