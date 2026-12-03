using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics.Imaging;
using Windows.Media.Capture;
using Windows.Media.Capture.Frames;
using Windows.Media.MediaProperties;
using Windows.Storage;

namespace Plaintext;

/// <summary>Where a sign-in QR code is read from: an image file, the screen, or the webcam (<see cref="QrCamera"/>).</summary>
static class Scan
{
    /// <summary>The code in an image file, if it has one. A big photo is scaled down first, which also reads faster.</summary>
    public static async Task<string?> FromFile(StorageFile file)
    {
        using var stream = await file.OpenReadAsync();
        var decoder = await BitmapDecoder.CreateAsync(stream);
        var scale = Math.Min(1, 2000.0 / Math.Max(decoder.OrientedPixelWidth, decoder.OrientedPixelHeight));
        var transform = new BitmapTransform
        {
            ScaledWidth = (uint)Math.Max(1, decoder.PixelWidth * scale),
            ScaledHeight = (uint)Math.Max(1, decoder.PixelHeight * scale),
        };
        using var bmp = await decoder.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied, transform,
            ExifOrientationMode.RespectExifOrientation, ColorManagementMode.ColorManageToSRgb);
        return await Task.Run(() => Read(bmp));
    }

    /// <summary>The code in a Bgra8 bitmap, if it has one.</summary>
    public static string? Read(SoftwareBitmap bmp)
    {
        var px = new byte[bmp.PixelWidth * bmp.PixelHeight * 4];
        bmp.CopyToBuffer(px.AsBuffer());
        return Qr.Read(px, bmp.PixelWidth, bmp.PixelHeight);
    }

    /// <summary>
    /// The code anywhere on the screens. Plaintext's own window is left out of the picture (it shows what's behind it),
    /// so the code can be open under it or next to it. Nothing is kept: the pixels stay in memory only.
    /// </summary>
    public static async Task<string?> FromScreen(IntPtr window)
    {
        Native.SetWindowDisplayAffinity(window, Native.WDA_EXCLUDEFROMCAPTURE);
        try
        {
            await Task.Delay(150); // for the screen to be drawn without it
            return await Task.Run(Capture);
        }
        finally { MainWindow.Instance.ApplyCapture(); }
    }

    static string? Capture()
    {
        int x = GetSystemMetrics(76), y = GetSystemMetrics(77), w = GetSystemMetrics(78), h = GetSystemMetrics(79); // the virtual screen
        var screen = GetDC(IntPtr.Zero);
        var dc = CreateCompatibleDC(screen);
        var bmp = CreateCompatibleBitmap(screen, w, h);
        var old = SelectObject(dc, bmp);
        var px = new byte[w * h * 4];
        try
        {
            BitBlt(dc, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT);
            SelectObject(dc, old); // GetDIBits wants the bitmap out of the DC
            var info = new BITMAPINFOHEADER { biSize = 40, biWidth = w, biHeight = -h, biPlanes = 1, biBitCount = 32 };
            if (GetDIBits(dc, bmp, 0, (uint)h, px, ref info, 0) == 0) throw new InvalidOperationException("GetDIBits failed");
        }
        finally
        {
            DeleteObject(bmp);
            DeleteDC(dc);
            ReleaseDC(IntPtr.Zero, screen);
        }
        for (var i = 3; i < px.Length; i += 4) px[i] = 255; // GDI leaves alpha at 0
        return Qr.Read(px, w, h);
    }

    const uint SRCCOPY = 0x00CC0020, CAPTUREBLT = 0x40000000;

    [StructLayout(LayoutKind.Sequential)]
    struct BITMAPINFOHEADER
    {
        public uint biSize;
        public int biWidth, biHeight;
        public ushort biPlanes, biBitCount;
        public uint biCompression, biSizeImage;
        public int biXPelsPerMeter, biYPelsPerMeter;
        public uint biClrUsed, biClrImportant;
    }

    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
    [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr dst, int x, int y, int w, int h, IntPtr src, int sx, int sy, uint rop);
    [DllImport("gdi32.dll")] static extern int GetDIBits(IntPtr dc, IntPtr bmp, uint start, uint lines, byte[] bits, ref BITMAPINFOHEADER info, uint usage);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
}

/// <summary>
/// The webcam, looking for a QR code: its picture shows in <see cref="Preview"/>, and the first code it reads goes to
/// the callback, on the UI thread. Frames stay in memory. <see cref="Stop"/> turns the camera off.
/// </summary>
sealed class QrCamera
{
    public readonly Image Preview = new() { Stretch = Microsoft.UI.Xaml.Media.Stretch.Uniform };
    readonly SoftwareBitmapSource picture = new();
    readonly DispatcherQueue ui = DispatcherQueue.GetForCurrentThread();
    readonly Action<string> found;
    MediaCapture? capture;
    MediaFrameReader? reader;
    int busy;
    bool stopped;

    QrCamera(Action<string> found)
    {
        this.found = found;
        Preview.Source = picture;
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(Preview, "Camera");
    }

    /// <summary>Turns the camera on; a <see cref="UserError"/> says why it couldn't.</summary>
    public static async Task<QrCamera> Start(Action<string> found)
    {
        var groups = await MediaFrameSourceGroup.FindAllAsync();
        var (group, source) = groups
            .SelectMany(g => g.SourceInfos.Where(s => s.SourceKind == MediaFrameSourceKind.Color).Select(s => (g, s)))
            .OrderBy(p => p.s.MediaStreamType == MediaStreamType.VideoPreview ? 0 : 1)
            .FirstOrDefault();
        if (group == null) throw new UserError("Plaintext can't find a camera on this PC. Open the code on this screen and choose Scan the screen, or choose an image of it.");
        var cam = new QrCamera(found) { capture = new MediaCapture() };
        try
        {
            await cam.capture.InitializeAsync(new MediaCaptureInitializationSettings
            {
                SourceGroup = group,
                // Alongside a video call that has it open.
                SharingMode = MediaCaptureSharingMode.SharedReadOnly,
                MemoryPreference = MediaCaptureMemoryPreference.Cpu,
                StreamingCaptureMode = StreamingCaptureMode.Video,
            });
            cam.reader = await cam.capture.CreateFrameReaderAsync(cam.capture.FrameSources[source.Id], MediaEncodingSubtypes.Bgra8);
            cam.reader.AcquisitionMode = MediaFrameReaderAcquisitionMode.Realtime;
            cam.reader.FrameArrived += cam.Arrived;
            if (await cam.reader.StartAsync() != MediaFrameReaderStartStatus.Success) throw new UserError("The camera didn't start. If another app is using it, close that app, then try again.");
            return cam;
        }
        catch (Exception e)
        {
            await cam.Stop();
            throw e switch
            {
                UserError => e,
                UnauthorizedAccessException => new UserError("Windows doesn't let Plaintext use the camera. Turn on camera access for Plaintext (or, outside the installed app, for desktop apps) in Windows Settings → Privacy & security → Camera, then try again."),
                _ => new UserError("The camera didn't start. If another app is using it, close that app, then try again."),
            };
        }
    }

    /// <summary>One frame at a time: while one is read, newer ones are dropped.</summary>
    void Arrived(MediaFrameReader r, MediaFrameArrivedEventArgs _)
    {
        if (Interlocked.Exchange(ref busy, 1) == 1) return;
        SoftwareBitmap? frame = null;
        try
        {
            using (var f = r.TryAcquireLatestFrame())
            {
                if (f?.VideoMediaFrame?.SoftwareBitmap is { } b) frame = SoftwareBitmap.Convert(b, BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied);
            }
            if (frame == null) { busy = 0; return; }
            var text = Scan.Read(frame);
            var shown = frame;
            frame = null;
            if (!ui.TryEnqueue(async () =>
            {
                try
                {
                    if (stopped) return;
                    await picture.SetBitmapAsync(shown);
                    if (text != null && !stopped) found(text);
                }
                catch (Exception) { /* a frame that didn't show */ }
                finally { shown.Dispose(); busy = 0; }
            })) { shown.Dispose(); busy = 0; }
        }
        catch (Exception) { frame?.Dispose(); busy = 0; }
    }

    public async Task Stop()
    {
        if (stopped) return;
        stopped = true;
        if (reader != null)
        {
            reader.FrameArrived -= Arrived;
            try { await reader.StopAsync(); } catch (Exception) { }
            reader.Dispose();
        }
        capture?.Dispose();
        picture.Dispose();
    }
}
