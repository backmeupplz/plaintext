using System.Diagnostics;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;
using WinRT.Interop;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// The newer version asks, before it registers as the app, and tells the older one to quit through its tray window. As
/// on Linux (upgrade.rs) the running app is never told what to start, so no program can name a file for it, and all it
/// takes is what any program of this Windows user could always do: click its icon and choose Quit Plaintext. That's how
/// 0.1.17 and earlier are told, too, having no message for it.
/// </summary>
static partial class Upgrade
{
    /// <summary>Someone opened Plaintext, rather than Windows starting it for a passkey (<c>-PluginActivated</c>).</summary>
    static bool Opened => !Environment.GetCommandLineArgs().Skip(1).Any(a => a.StartsWith('-'));

    /// <summary>
    /// Offer to restart an older Plaintext that has this data folder. Returns once it has quit, or the person said not
    /// now, or nothing older runs; what follows is a usual start, which hands over to one still there.
    /// </summary>
    public static async Task Offer(string key)
    {
        if (!Opened) return;
        try
        {
            if (!Mutex.TryOpenExisting(@"Local\" + key, out var held)) return;
            held.Dispose();
        }
        catch (UnauthorizedAccessException) { return; } // it runs as administrator, and Windows lets nothing through to it
        var (tray, older) = Running(key);
        // A copy that doesn't tell its folder may be another folder's, while the one with this folder is still starting
        // and has no window yet.
        if (tray != IntPtr.Zero && !Tray.TakesQuit(tray)) { await Task.Delay(500); (tray, older) = Running(key); }
        if (tray == IntPtr.Zero || !older) return;
        Task gone;
        try { gone = Process.GetProcessById((int)Native.ProcessOf(tray)).WaitForExitAsync(); }
        catch (Exception) { return; } // it just quit, or isn't ours to wait for
        await Ask(tray, gone);
    }

    /// <summary>Bring the running copy with this data folder forward; false when there's no telling which one that is.</summary>
    public static bool Raise(string key)
    {
        if (!Opened || Running(key).Tray is var tray && tray == IntPtr.Zero) return false;
        Raise(tray);
        return true;
    }

    static void Raise(IntPtr tray)
    {
        Native.AllowSetForegroundWindow(Native.ASFW_ANY);
        Tray.Click(tray);
    }

    static (IntPtr Tray, bool Older) Running(string key)
    {
        var trays = Tray.All();
        var (i, older) = Pick(trays.Select(Native.TitleOf).ToArray(), key, Version);
        return i < 0 ? (IntPtr.Zero, false) : (trays[i], older);
    }

    static async Task Ask(IntPtr tray, Task gone)
    {
        // This window closes before the main one opens, which would otherwise end the app. The main one ends it itself.
        Application.Current.DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;
        var answer = new TaskCompletionSource<bool>();
        var heading = L("Restart Plaintext to update?");
        var open = L("The older version is still open. Save or close what you have open there, then restart.");
        // 0.1.17 and earlier quit without asking about what's open, so this says it first.
        var text = T(Tray.TakesQuit(tray) ? Lf("An older version is still running. Restarting locks it and opens version {version}.", ("version", Version)) : open);
        var restart = Primary(L("Restart"), () => answer.TrySetResult(true));
        var later = Secondary(L("Not now"), () => answer.TrySetResult(false));
        var buttons = new Grid { ColumnSpacing = 8, Margin = new Thickness(0, 12, 0, 0) };
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        Grid.SetColumn(later, 1);
        buttons.Children.Add(restart);
        buttons.Children.Add(later);
        var content = Col(12, Title(heading, 20), text, buttons).Also(c => { c.Padding = new Thickness(24); c.VerticalAlignment = VerticalAlignment.Top; });
        var root = new Grid { Children = { content } };
        root.ActualThemeChanged += (_, _) => Colors();
        Localize(root);
        Colors();

        var w = new Window { Title = "Plaintext", Content = root };
        var hwnd = WindowNative.GetWindowHandle(w);
        w.AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "plaintext.ico"));
        w.AppWindow.SetPresenter(OverlappedPresenter.CreateForDialog());
        Place(180);
        content.SizeChanged += (_, _) => Place(content.ActualHeight);
        content.Loaded += (_, _) => Focus();
        root.KeyDown += (_, e) => { if (e.Key == VirtualKey.Escape) answer.TrySetResult(false); };
        var closed = false;
        w.Closed += (_, _) => { closed = true; answer.TrySetResult(false); };
        Screenshots.Watch(root, "restart.txt");
        w.Activate();
        Native.SetForegroundWindow(hwnd);

        while (true)
        {
            // The older one may also quit meanwhile, from its icon's menu say: nothing left to ask.
            await Task.WhenAny(answer.Task, gone);
            if (gone.IsCompleted || !answer.Task.Result) break;
            restart.IsEnabled = later.IsEnabled = false;
            await Tray.Quit(tray);
            await Task.WhenAny(gone, Task.Delay(3000));
            if (gone.IsCompleted || closed) break;
            // Still there: it asks about an import or changes it has open, or waits for the server. It comes forward
            // with its question, and this goes on by itself once it has quit.
            Raise(tray);
            text.Text = open;
            restart.IsEnabled = later.IsEnabled = true;
            Focus(); // lost when they were disabled
            answer = new();
        }
        if (!closed) w.Close();

        // The question is read out with the button that has the focus.
        void Focus()
        {
            AutomationProperties.SetHelpText(restart, $"{heading} {text.Text}");
            restart.Focus(FocusState.Programmatic);
        }

        void Colors()
        {
            P.Set(root.ActualTheme == ElementTheme.Dark);
            root.Background = P.Bg;
        }

        // In the middle of the screen, as high as its text.
        void Place(double height)
        {
            var scale = Native.GetDpiForWindow(hwnd) / 96.0;
            w.AppWindow.ResizeClient(new((int)(440 * scale), (int)Math.Ceiling(height * scale)));
            var (area, size) = (DisplayArea.GetFromWindowId(w.AppWindow.Id, DisplayAreaFallback.Primary).WorkArea, w.AppWindow.Size);
            w.AppWindow.Move(new(area.X + (area.Width - size.Width) / 2, area.Y + (area.Height - size.Height) / 2));
        }
    }
}
