using System.ComponentModel;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using Microsoft.Win32.SafeHandles;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Win32;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Where the browser extension (through plaintext-native-host.exe, which the browser starts) and the CLI reach the app:
/// a named pipe only this Windows user may open, named after the user's SID, as host/src/lib.rs looks for it. Each
/// connection carries questions and answers in native messaging's framing (a little-endian u32 length, then JSON),
/// which <see cref="Clients"/> answers on the UI thread. At every start the app also registers the host with Chrome,
/// Edge and Firefox for this user.
/// </summary>
sealed class ClientPipe : IClientPrompts
{
    const string HostName = "com.borodutch.plaintext";
    /// <summary>The extension's ids: Chrome's first comes from the `key` extension/package.py pins, its second is the
    /// Chrome Web Store's, its third Edge Add-ons', its fourth Opera add-ons', and Firefox's is its gecko id.</summary>
    static readonly string[] ChromeOrigins = ["chrome-extension://oiedliedmgidafknmdphlncdppjdiapb/", "chrome-extension://gnnkojaoiihmpgkdnoakmeoiolfecnho/", "chrome-extension://iifgpbmpdfbmkfomjldgpdnhejollefe/", "chrome-extension://hkhblccfbkjfhlmcdpkcdabggjnejhfd/"];
    const string FirefoxId = "plaintext@getplaintext.org";
    /// <summary>Questions are small; anything bigger is refused unread.</summary>
    const int MaxAsk = 64 * 1024;

    readonly MainWindow window;
    public readonly Clients Clients;

    ClientPipe(MainWindow window)
    {
        this.window = window;
        Clients = new Clients(window.Model, this);
    }

    public static ClientPipe Start(MainWindow window)
    {
        var pipe = new ClientPipe(window);
        try { if (!Native.StoreBuild) Register(); }
        catch (Exception) { /* a locked file or a policy-locked key: the extension then just doesn't find the host */ }
        _ = Task.Run(() => Serve($"{HostName}-{WindowsIdentity.GetCurrent().User!.Value}", pipe.Talk));
        return pipe;
    }

    /// <summary>Listen on the pipe called <paramref name="name"/> until <paramref name="stop"/>, and give each client to
    /// <paramref name="talk"/>. <paramref name="held"/> hears whether the name is the app's.</summary>
    internal static async Task Serve(string name, Func<NamedPipeServerStream, Task> talk, Action<bool>? held = null, CancellationToken stop = default)
    {
        // The first instance must be the pipe's first: one that someone else (another Windows user) made first would
        // let them in. An instance of the app's is always open from then on, so the name stays the app's: a connected
        // one is answered (and so maybe closed, when its client has left already) only once the next one listens.
        var first = true;
        NamedPipeServerStream? failed = null; // kept until its replacement holds the name
        NamedPipeServerStream? taken = null; // connected, and kept unanswered until its replacement holds the name
        while (!stop.IsCancellationRequested)
        {
            NamedPipeServerStream server;
            try { server = Create(name, first); }
            catch (Exception)
            {
                // Taken, or a passing failure: the clients don't talk to another user's pipe anyway, so start over as
                // the first instance once the app's own connections have closed.
                failed?.Dispose();
                failed = null;
                first = true;
                if (taken != null) _ = talk(taken);
                taken = null;
                held?.Invoke(false);
                try { await Task.Delay(TimeSpan.FromSeconds(5), stop); }
                catch (OperationCanceledException) { }
                continue;
            }
            failed?.Dispose();
            failed = null;
            first = false;
            if (taken != null) _ = talk(taken);
            taken = null;
            held?.Invoke(true);
            try { await server.WaitForConnectionAsync(stop); }
            catch (Exception) { failed = server; continue; } // a client that left before it was taken
            taken = server;
        }
        failed?.Dispose();
        taken?.Dispose();
    }

    /// <summary>
    /// One instance of the pipe, as <c>PipeOptions.CurrentUserOnly</c> makes it (only this Windows user may open it), that
    /// also turns away clients on other computers: .NET has no option for <c>PIPE_REJECT_REMOTE_CLIENTS</c>, and this
    /// same account over the network (SMB) would pass the user check.
    /// </summary>
    static unsafe NamedPipeServerStream Create(string name, bool first)
    {
        using var me = WindowsIdentity.GetCurrent();
        var acl = new PipeSecurity();
        // Full control, as .NET gives it, so the app can open more instances.
        acl.AddAccessRule(new PipeAccessRule(me.Owner!, PipeAccessRights.FullControl, AccessControlType.Allow));
        acl.SetOwner(me.Owner!);
        fixed (byte* sd = acl.GetSecurityDescriptorBinaryForm())
        {
            var sa = new SecurityAttributes { Length = sizeof(SecurityAttributes), Descriptor = (nint)sd };
            const uint Duplex = 3, Overlapped = 0x40000000, FirstInstance = 0x80000, RejectRemote = 8, Unlimited = 255;
            var handle = CreateNamedPipeW($@"\\.\pipe\{name}", Duplex | Overlapped | (first ? FirstInstance : 0), RejectRemote, Unlimited, 0, 0, 0, ref sa);
            if (handle.IsInvalid) throw new Win32Exception(Marshal.GetLastPInvokeError());
            return new NamedPipeServerStream(PipeDirection.InOut, isAsync: true, isConnected: false, handle);
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct SecurityAttributes
    {
        public int Length;
        public nint Descriptor;
        public int Inherit;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafePipeHandle CreateNamedPipeW(string name, uint openMode, uint pipeMode, uint maxInstances, uint outBuffer, uint inBuffer, uint timeout, ref SecurityAttributes sa);

    async Task Talk(NamedPipeServerStream pipe)
    {
        using var _ = pipe;
        try
        {
            while (true)
            {
                // A connection that says nothing for a while is dropped, so idle ones don't pile up.
                using var idle = new CancellationTokenSource(TimeSpan.FromMinutes(5));
                var len = new byte[4];
                await pipe.ReadExactlyAsync(len, idle.Token);
                var n = BitConverter.ToInt32(len);
                if (n < 0 || n > MaxAsk) return;
                var body = new byte[n];
                await pipe.ReadExactlyAsync(body, idle.Token);
                JsonNode? msg;
                try { msg = JsonNode.Parse(body); }
                catch (Exception) { msg = null; }
                var reply = Encoding.UTF8.GetBytes((await OnUi(msg)).ToJsonString());
                if (reply.Length > Clients.MaxReply - 4)
                    reply = Encoding.UTF8.GetBytes(Clients.Error("refused", "That's too big to send to the browser. Open it in the Plaintext app.").ToJsonString());
                await pipe.WriteAsync((byte[])[.. BitConverter.GetBytes(reply.Length), .. reply]);
                await pipe.FlushAsync();
            }
        }
        catch (Exception) { /* the client went away */ }
    }

    Task<JsonObject> OnUi(JsonNode? msg)
    {
        Passkeys.Stay();
        // The pipe's work after the answer doesn't run on the UI thread.
        var done = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);
        if (!window.DispatcherQueue.TryEnqueue(async () =>
        {
            try { done.SetResult(await Clients.Answer(msg)); }
            catch (Exception e) { done.SetResult(Clients.Error("refused", e.Message)); }
        }))
            done.SetResult(Clients.Error("no_app", "Plaintext is closing. Open it again, then try again."));
        return done.Task;
    }

    // ----- The prompts (UI thread) -----

    XamlRoot? Root => window.Content?.XamlRoot;

    /// <summary>The window was in the notification area when a request brought it up: it goes back there once answered.</summary>
    bool fromTray;

    /// <summary>The window the person was in when a request brought Plaintext's up, for <see cref="Done"/>.</summary>
    nint before;

    void Up()
    {
        if (!Native.OursInFront()) before = Native.GetForegroundWindow();
        if (!window.AppWindow.IsVisible) fromTray = true;
        window.Raise();
    }

    /// <summary>Hidden again rather than left for the person to close, which can lock Plaintext and the browser with it (Lock when the window closes).</summary>
    void Down()
    {
        before = 0;
        if (!fromTray) return;
        fromTray = false;
        window.AppWindow.Hide();
        // Nothing stays open unseen (a server's notice that came up meanwhile, say): it would refuse the next request.
        if (window.Content?.XamlRoot != null) window.ClosePopups();
    }

    public void ShowUnlock() => Up();

    public void KeepShown() => (fromTray, before) = (false, 0);

    public void Done()
    {
        var back = before;
        Down();
        if (back == 0) return;
        if (Native.OursInFront()) Native.SetForegroundWindow(back);
        // Shown above it without the keyboard (MainWindow.Raise): behind it again.
        else if (Native.GetForegroundWindow() == back) Native.PutAfter(window.Hwnd, back);
    }

    public void StepAside()
    {
        var tray = fromTray;
        Done();
        // After the browser has the focus back: minimizing the window in front would hand it to whichever is next.
        if (!tray) (window.AppWindow.Presenter as OverlappedPresenter)?.Minimize();
    }

    public async Task OutOfFront()
    {
        for (var i = 0; i < 20 && Native.OursInFront(); i++) await Task.Delay(50);
    }

    public async Task<bool> Pair(string name, string code)
    {
        Up();
        try { return await Answered(PairDialog(name, code)); }
        finally { Down(); }
    }

    ContentDialog PairDialog(string name, string code)
    {
        var d = new ContentDialog
        {
            XamlRoot = Root,
            Title = Lf("Pair {name} with Plaintext?", ("name", name)),
            Content = Col(12,
                T(Lf("{name} shows a pairing code. Pair only if it's this one:", ("name", name))),
                T(code, 28, semibold: true, mono: true),
                Muted(Lf("Once paired, {name} can ask to use your vaults, and Plaintext asks you each time it unlocks. Remove it any time in Settings.", ("name", name)))),
            PrimaryButtonText = L("Pair"),
            CloseButtonText = L("Don't pair"),
            DefaultButton = ContentDialogButton.Close,
        }.Localized();
        return d;
    }

    /// <summary>The dialog's answer; one left open goes away after <see cref="Clients.Wait"/>, as a no, so other requests don't wait forever.</summary>
    async Task<bool> Answered(ContentDialog d, CancellationToken ct = default)
    {
        // Not `TryEnqueue(d.Hide)`: CsWinRT takes a delegate on a WinRT object for that object, and the call fails.
        using var stop = ct.Register(() => window.DispatcherQueue.TryEnqueue(() => d.Hide()));
        // Another dialog is open: one can't open over it.
        Task<ContentDialogResult> shown;
        try { shown = d.ShowAsync().AsTask(); }
        catch (Exception) { return false; }
        if (await Task.WhenAny(shown, Task.Delay(Clients.Wait)) != shown) d.Hide();
        try { return await shown == ContentDialogResult.Primary; }
        catch (Exception) { return false; }
    }

    /// <summary>As <see cref="Answered"/>, with a way out below what <paramref name="d"/> shows: the browser asks instead (<see cref="BrowserInstead"/>).</summary>
    async Task<bool> AnsweredOrBrowser(ContentDialog d, CancellationToken ct)
    {
        var instead = false;
        var content = (UIElement)d.Content;
        d.Content = null; // it can't be in two places
        // In the text's line, in words longer than a dialog's button takes.
        var link = Link(L("Use the browser or a security key"), () => { instead = true; d.Hide(); });
        link.HorizontalAlignment = HorizontalAlignment.Left;
        link.Padding = new Thickness(0, 4, 0, 4);
        // Not where the keyboard starts: an Enter meant for the page would press it.
        link.IsTabStop = false;
        d.Opened += (_, _) => link.IsTabStop = true;
        d.Content = Col(12, content, link);
        var yes = await Answered(d, ct);
        return instead ? throw new BrowserInstead() : yes;
    }

    public async Task<bool> Allow(string message)
    {
        try { return await Ask(message, null); }
        finally { Down(); }
    }

    public async Task<bool> Ask(string message, string? detail)
    {
        Up();
        if (window.Model.HelloAvailable) return await window.Model.Verify(detail == null ? message : $"{message}\n\n{detail}");
        // No Windows Hello on this PC: the app asks itself, in its own window.
        if (Root == null) return false;
        return await Answered(new ContentDialog
        {
            XamlRoot = Root,
            Title = message,
            Content = detail == null ? null : T(detail),
            PrimaryButtonText = L("Allow"),
            CloseButtonText = L("Don't allow"),
            DefaultButton = ContentDialogButton.Close,
        }.Localized());
    }

    // ----- Passkeys (Core/ClientPasskeys.cs) -----

    public bool InSight => !window.OutOfSight;
    public bool AnswersPasskeys => !Passkeys.Supported && !Native.StoreBuild && window.Model.Store.BrowserPasskeys;
    public void Notify(string text) => window.Notify(text);

    /// <summary>The window up, with nothing over it: only one dialog can be open, and one the person left there is in front of them now, to close first.</summary>
    public async Task Ready(CancellationToken ct)
    {
        Up();
        for (var i = 0; i < 100 && Root == null; i++) await Task.Delay(50, ct); // a window just shown
        while (Microsoft.UI.Xaml.Media.VisualTreeHelper.GetOpenPopupsForXamlRoot(Root).Any(p => p.Child is ContentDialog)) await Task.Delay(200, ct);
        if (window.Model.Locked) throw new OperationCanceledException();
    }

    public async Task<int> PickPasskey(string message, string detail, IReadOnlyList<uniffi.plaintext_ffi.PasskeyInfo> found, bool verify, CancellationToken ct)
    {
        await Ready(ct);
        var hello = verify && window.Model.HelloAvailable;
        var pick = 0;
        if (found.Count > 1 || !hello)
        {
            var list = found.Count > 1 ? Passkeys.List(found) : null;
            var d = new ContentDialog
            {
                XamlRoot = Root,
                Title = message,
                Content = list == null ? T(detail) : Col(12, T(detail), list),
                PrimaryButtonText = L("Sign in"),
                CloseButtonText = L("Cancel"),
                // Without Windows Hello next, an Enter meant for the page is no yes.
                DefaultButton = hello ? ContentDialogButton.Primary : ContentDialogButton.Close,
            }.Localized();
            if (!await AnsweredOrBrowser(d, ct)) return -1;
            pick = list?.SelectedIndex ?? 0;
        }
        ct.ThrowIfCancellationRequested();
        return !hello || await window.Model.Verify($"{message}\n\n{detail}", ct) ? pick : -1;
    }

    public async Task<uniffi.plaintext_ffi.PasskeyPlace?> PlacePasskey(uniffi.plaintext_ffi.WebauthnRequest r, string detail, bool verify, CancellationToken ct)
    {
        await Ready(ct);
        var hello = verify && window.Model.HelloAvailable;
        var (d, place) = Passkeys.PlaceDialog(window, r.RpId, r.RpName, r.UserName, r.UserHandle, detail);
        if (!hello) d.DefaultButton = ContentDialogButton.Close;
        if (!await AnsweredOrBrowser(d, ct) || place() is not { } pick) return null;
        ct.ThrowIfCancellationRequested();
        return !hello || await window.Model.Verify((string)d.Title, ct) ? pick : null;
    }

    public async Task<bool> PasskeyExists(string message, string detail, CancellationToken ct)
    {
        await Ready(ct);
        return await Answered(new ContentDialog { XamlRoot = Root, Title = message, Content = T(detail), PrimaryButtonText = L("OK"), DefaultButton = ContentDialogButton.Primary }.Localized(), ct);
    }

    // ----- Registration -----

    /// <summary>
    /// The host and its two manifests in %LOCALAPPDATA%\Plaintext\native, where every browser may run it (an MSIX's own
    /// folder may not be), and the browsers' registry keys for this user pointing at them. Written only when they'd change.
    /// Not in the Store build, whose keys no browser would see.
    /// </summary>
    static void Register()
    {
        var dir = Directory.CreateDirectory(Path.Combine(MainWindow.DataDir, "native")).FullName;
        var src = Path.Combine(AppContext.BaseDirectory, "plaintext-native-host.exe");
        var host = Path.Combine(dir, "plaintext-native-host.exe");
        if (!File.Exists(src)) return;
        // What the host starts when the person asks the browser for Plaintext and it isn't running (host/src/main.rs).
        Write(Path.Combine(dir, "app"), Passkeys.Packaged() ? $@"shell:AppsFolder\{Windows.ApplicationModel.Package.Current.Id.FamilyName}!Plaintext" : Environment.ProcessPath!);
        // A browser still running the old copy holds it open: the next start tries again.
        if (!File.Exists(host) || !File.ReadAllBytes(host).AsSpan().SequenceEqual(File.ReadAllBytes(src))) File.Copy(src, host, overwrite: true);
        static JsonObject Manifest(string host, string key, params string[] ids) => new()
        {
            ["name"] = HostName, ["description"] = "Plaintext for Windows", ["path"] = host, ["type"] = "stdio", [key] = new JsonArray([.. ids.Select(i => (JsonNode?)i)]),
        };
        var chrome = Path.Combine(dir, $"{HostName}.chrome.json");
        var firefox = Path.Combine(dir, $"{HostName}.firefox.json");
        Write(chrome, Manifest(host, "allowed_origins", ChromeOrigins).ToJsonString());
        Write(firefox, Manifest(host, "allowed_extensions", FirefoxId).ToJsonString());
        foreach (var (key, file) in new[] { (@"Software\Google\Chrome", chrome), (@"Software\Microsoft\Edge", chrome), (@"Software\Mozilla", firefox) })
        {
            using var k = Registry.CurrentUser.CreateSubKey($@"{key}\NativeMessagingHosts\{HostName}");
            if (k.GetValue(null) as string != file) k.SetValue(null, file);
        }
    }

    static void Write(string path, string text)
    {
        if (!File.Exists(path) || File.ReadAllText(path) != text) File.WriteAllText(path, text);
    }
}
