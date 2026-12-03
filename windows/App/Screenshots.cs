using System.Runtime.InteropServices.WindowsRuntime;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics.Imaging;

namespace Plaintext;

/// <summary>
/// For UI.md's screenshots of each state, only when PLAINTEXT_SCREENSHOTS names a folder: a file shot.txt appearing
/// there makes the window draw its content, open dialogs and menus included, into the folder as the PNG the file names,
/// then the file goes. It's drawn by XAML itself, so it works where screen capture of WinUI windows comes out black
/// (some GPU and remote setups).
/// </summary>
static class Screenshots
{
    // Only in a build made for it (windows\build.ps1 -Screenshots): it draws secrets on screen into files.
#if SCREENSHOTS
    public static readonly string? Dir = Environment.GetEnvironmentVariable("PLAINTEXT_SCREENSHOTS") is { Length: > 0 } d ? d : null;
#else
    public static readonly string? Dir = null;
#endif

    /// <summary>PLAINTEXT_NO_HELLO=1, in a screenshots build only: Windows Hello counts as not set up, for a PC where nobody can answer its prompts.</summary>
    public static bool NoHello => Dir != null && Environment.GetEnvironmentVariable("PLAINTEXT_NO_HELLO") == "1";

    static readonly List<FileSystemWatcher> watchers = [];

    /// <summary>Each window watches its own trigger file: shot.txt for the main window, quick.txt for Quick Access.</summary>
    public static void Watch(UIElement root, string trigger)
    {
        if (Dir == null) return;
        var queue = root.DispatcherQueue;
        var watcher = new FileSystemWatcher(Dir, trigger) { EnableRaisingEvents = true };
        watchers.Add(watcher);
        watcher.Created += (_, _) => queue.TryEnqueue(async () =>
        {
            var file = Path.Combine(Dir, trigger);
            try
            {
                await Task.Delay(100);
                await Take(root, File.ReadAllText(file).Trim());
            }
            catch (Exception e) { File.WriteAllText(Path.Combine(Dir, "shot-error.txt"), e.ToString()); }
            finally { File.Delete(file); }
        });
    }

    static async Task Take(UIElement root, string name)
    {
        var (w, h, px) = await Draw(root);
        var scale = root.XamlRoot.RasterizationScale;
        // Dialogs, menus and flyouts live in popups over the window: each is drawn and laid over at its place.
        foreach (var popup in VisualTreeHelper.GetOpenPopupsForXamlRoot(root.XamlRoot))
        {
            if (popup.Child is not FrameworkElement child || child.ActualWidth == 0) continue;
            var at = child.TransformToVisual(root).TransformPoint(new Windows.Foundation.Point(0, 0));
            var (cw, ch, cpx) = await Draw(child);
            Over(px, w, h, cpx, cw, ch, (int)(at.X * scale), (int)(at.Y * scale));
        }
        using var file = File.Create(Path.Combine(Dir!, name + ".png"));
        var enc = await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId, file.AsRandomAccessStream());
        enc.SetPixelData(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied, (uint)w, (uint)h, 96, 96, px);
        await enc.FlushAsync();
    }

    static async Task<(int, int, byte[])> Draw(UIElement e)
    {
        var r = new RenderTargetBitmap();
        await r.RenderAsync(e);
        return (r.PixelWidth, r.PixelHeight, (await r.GetPixelsAsync()).ToArray());
    }

    /// <summary>Premultiplied BGRA <paramref name="top"/> over <paramref name="dst"/> at (x, y).</summary>
    static void Over(byte[] dst, int w, int h, byte[] top, int tw, int th, int x, int y)
    {
        for (var j = 0; j < th; j++)
        {
            var dy = y + j;
            if (dy < 0 || dy >= h) continue;
            for (var i = 0; i < tw; i++)
            {
                var dx = x + i;
                if (dx < 0 || dx >= w) continue;
                var s = (j * tw + i) * 4;
                var d = (dy * w + dx) * 4;
                var a = top[s + 3];
                for (var c = 0; c < 4; c++) dst[d + c] = (byte)(top[s + c] + dst[d + c] * (255 - a) / 255);
            }
        }
    }
}
