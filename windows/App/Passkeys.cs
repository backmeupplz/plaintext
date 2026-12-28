using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Plaintext as a Windows passkey provider, through Windows 11's WebAuthn plugin API (24H2/25H2 builds from .6725 on).
/// Once turned on in Settings and then in Windows Settings → Accounts → Passkeys → Advanced options, Edge, Chrome and
/// other WebAuthn clients save passkeys to Plaintext's vaults and sign in with them: Windows calls the COM class the
/// package declares (AppxManifest.xml), starting Plaintext with -PluginActivated when it isn't running. That needs
/// package identity, so with an unpackaged Plaintext (the portable zip) the browser extension asks instead (Core/ClientPasskeys.cs).
///
/// Every operation checks the person: the unlock it needed, or else Windows Hello through the plugin API, since the
/// passkeys Rust makes always say the user was verified. Windows keeps a list of the passkeys (sites and usernames, no
/// keys) to offer them before Plaintext is unlocked; it's brought up to date as accounts unlock and change.
/// </summary>
static class Passkeys
{
    public static readonly Guid Clsid = new("5f0fdb70-1158-457a-b0ba-ef847539c84f");

    /// <summary>Plaintext has package identity and Windows has the plugin API.</summary>
    public static readonly bool Supported = Packaged() && NativeLibrary.TryLoad("webauthn.dll", out var lib) && NativeLibrary.TryGetExport(lib, "WebAuthNPluginAddAuthenticator", out _);

    /// <summary>null: not added to Windows; false: added but off in Windows Settings; true: on.</summary>
    public static bool? State { get; private set; }

    static MainWindow window = null!;
    static Model model = null!;
    static bool hidden;
    /// <summary><see cref="hidden"/> from before a new passkey's prompt brought the window up.</summary>
    static bool unseen;
    static readonly Authenticator authenticator = new();
    static readonly object syncGate = new();
    static WebAuthn.StatusCallback? statusCallback; // kept alive: Windows calls it for the process's lifetime
    sealed record Op(Guid Id, CancellationTokenSource Cancel);
    static volatile Op? current;
    static int busy;
    /// <summary>The operation unlocked with Windows Hello while Plaintext was in the background: it locks again after.</summary>
    static bool relock;
    /// <summary>This operation brought the window up itself (the account picker).</summary>
    static bool raised;
    static int quitTurn;

    /// <summary>
    /// Serve Windows' calls from now on. <paramref name="startedByWindows"/>: Windows started Plaintext for a passkey
    /// (-PluginActivated), so the window stays hidden unless the operation needs it, and Plaintext quits when idle.
    /// </summary>
    public static void Start(MainWindow w, bool startedByWindows)
    {
        if (!Supported) return;
        window = w;
        model = w.Model;
        hidden = startedByWindows;
        ReadState();
        // From a thread-pool (MTA) thread: Windows' calls then come in on RPC threads, which may wait for the UI thread.
        Task.Run(() =>
        {
            var clsid = Clsid;
            Ole.CoRegisterClassObject(ref clsid, new Factory(), Ole.CLSCTX_LOCAL_SERVER, Ole.REGCLS_MULTIPLEUSE, out _);
            try { UpdateInfo(); } catch (Exception) { } // no disk, say: the next start tries again
        });
        // Turned off and on in Windows Settings, Windows' list may be empty again: it's listed afresh.
        statusCallback = _ => window.DispatcherQueue.TryEnqueue(() => { ReadState(); lastSynced = ""; model.Reload(); });
        var c = Clsid;
        WebAuthn.WebAuthNPluginRegisterStatusChangeCallback(statusCallback, IntPtr.Zero, ref c, out _);
        var queued = false;
        model.Changed += () =>
        {
            if (queued) return;
            queued = true;
            window.DispatcherQueue.TryEnqueue(() => { queued = false; Sync(); });
        };
        if (!hidden) return;
        // Once the window comes to the front, the person has seen Plaintext: it stays, as if they had started it.
        window.Activated += (_, e) => { if (e.WindowActivationState != WindowActivationState.Deactivated) hidden = false; };
        QuitWhenIdle();
    }

    /// <summary>A browser or the CLI uses the copy Windows started for a passkey: it stays, as one the person started would.</summary>
    public static void Stay() => (hidden, unseen) = (false, false);

    static void ReadState()
    {
        var c = Clsid;
        State = WebAuthn.WebAuthNPluginGetAuthenticatorState(ref c, out var s) < 0 ? null : s == 1;
    }

    // ----- Settings -----

    /// <summary>Add Plaintext to Windows' passkey providers, then open the page where it's turned on.</summary>
    public static async Task TurnOn()
    {
        await Task.Run(() =>
        {
            Check(WebAuthn.Add("Plaintext", Clsid, "getplaintext.org", Logo(), Info));
        });
        model.Store.SetRaw(InfoKey, Convert.ToHexString(Info));
        ReadState();
        lastSynced = "";
        Sync();
        await Windows.System.Launcher.LaunchUriAsync(new Uri("ms-settings:passkeys-advancedoptions"));
    }

    const string InfoKey = "passkeysInfo";
    static byte[] Info => Ctap.Info(Guid.Empty, PassesPrf);
    static string Logo() => Convert.ToBase64String(File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, "Assets", "logo.svg")));

    /// <summary>Tell Windows what Plaintext can do now when it was added before that changed (PRF, or Windows learned it).</summary>
    static void UpdateInfo()
    {
        var info = Convert.ToHexString(Info);
        if (State == null || model.Store.Raw(InfoKey) == info) return;
        if (WebAuthn.Update("Plaintext", Clsid, Logo(), Info) >= 0) model.Store.SetRaw(InfoKey, info);
    }

    /// <summary>Remove Plaintext from Windows' passkey providers, and with it Windows' list of its passkeys.</summary>
    public static async Task TurnOff()
    {
        var c = Clsid;
        await Task.Run(() => Check(WebAuthn.WebAuthNPluginRemoveAuthenticator(ref c)));
        model.Store.SetRaw(SyncedKey, null);
        ReadState();
        lastSynced = "";
    }

    public static Task OpenWindowsSettings() => Windows.System.Launcher.LaunchUriAsync(new Uri("ms-settings:passkeys-advancedoptions")).AsTask();

    // ----- Windows' list of passkeys -----

    const string SyncedKey = "passkeysListed";
    static string lastSynced = "";
    static int syncTurn;

    /// <summary>
    /// Bring Windows' list up to date with the unlocked accounts' passkeys. A locked account's stay listed (choosing one
    /// asks to unlock); a signed-out account's go. Which credential ids each account listed is kept in the settings file.
    /// </summary>
    static void Sync()
    {
        if (State == null) return;
        var unlocked = model.Accounts.Select(a => a.Id).ToHashSet();
        var known = model.Known.Select(k => k.Id).ToHashSet();
        var turn = ++syncTurn;
        // Off the UI thread: this runs on every change on screen, and reads every login.
        Task.Run(() =>
        {
            lock (syncGate)
            {
                if (turn != Volatile.Read(ref syncTurn)) return; // a newer one is queued behind this
                try
                {
                    var mine = model.Core.AutofillIdentities().Where(i => i.CredentialId.Length > 0 && unlocked.Contains(i.AccountId)).ToList();
                    // An account locked meanwhile isn't in there: its passkeys stay listed, so this waits for the sync its lock queued.
                    if (!unlocked.IsSubsetOf(model.Core.Accounts().Select(a => a.Id))) return;
                    var key = string.Join(",", known.Order()) + "|" + string.Join(",", unlocked.Order()) + "|" + string.Join(",", mine.Select(i => i.AccountId + Convert.ToBase64String(i.CredentialId) + i.Host + i.User));
                    if (key == lastSynced) return;
                    Push(unlocked, known, mine);
                    lastSynced = key;
                }
                catch (Exception) { } // tried again on the next change
            }
        });
    }

    static void Push(HashSet<string> unlocked, HashSet<string> known, List<AutofillIdentity> mine)
    {
        var listed = JsonSerializer.Deserialize<Dictionary<string, string[]>>(model.Store.Raw(SyncedKey) ?? "{}") ?? [];
        // What's listed for these accounts goes, and so does any of theirs Windows still has (a write that failed half way).
        var stale = listed.Where(p => unlocked.Contains(p.Key) || !known.Contains(p.Key)).SelectMany(p => p.Value)
            .Concat(mine.Select(i => Convert.ToBase64String(i.CredentialId))).ToHashSet();
        if (stale.Count > 0)
        {
            var gone = WebAuthn.ListedCredentials(Clsid).Where(d => stale.Contains(Convert.ToBase64String(d.Id))).ToList();
            if (gone.Count > 0) Check(WebAuthn.RemoveCredentials(Clsid, gone));
        }
        // Once each (a vault shared with another account here lists it twice), and only with the user handle Windows needs.
        var add = mine.Where(i => i.UserHandle.Length > 0).DistinctBy(i => Convert.ToBase64String(i.CredentialId))
            .Select(i => new WebAuthn.Credential(i.CredentialId, i.Host, i.Host, i.UserHandle, i.User, i.User)).ToList();
        if (add.Count > 0) Check(WebAuthn.AddCredentials(Clsid, add));
        foreach (var id in listed.Keys.Where(k => unlocked.Contains(k) || !known.Contains(k)).ToList()) listed.Remove(id);
        foreach (var g in mine.GroupBy(i => i.AccountId)) listed[g.Key] = [.. g.Select(i => Convert.ToBase64String(i.CredentialId))];
        model.Store.SetRaw(SyncedKey, JsonSerializer.Serialize(listed));
    }

    // ----- Operations -----

    /// <summary>
    /// Run one of Windows' requests: check its signature (only Windows holds the key, so another app can't ask for a
    /// sign-in), run <paramref name="op"/> on the UI thread and wait for it here, on the RPC thread.
    /// </summary>
    static int Serve(IntPtr request, IntPtr response, Func<byte[], IntPtr, Guid, CancellationToken, Task<byte[]>> op)
    {
        try
        {
            if (request == IntPtr.Zero || response == IntPtr.Zero) return HResult.E_INVALIDARG;
            Marshal.StructureToPtr(new WebAuthn.OperationResponse(), response, false);
            var req = Marshal.PtrToStructure<WebAuthn.OperationRequest>(request);
            var body = Bytes(req.PbEncodedRequest, req.CbEncodedRequest);
            if (!SignedByWindows(body, Bytes(req.PbRequestSignature, req.CbRequestSignature))) return HResult.NTE_BAD_SIGNATURE;
            if (Interlocked.Exchange(ref busy, 1) == 1) return HResult.ERROR_BUSY;
            // Windows cancels an operation the person or the site gave up on; this ends one it never does (a crashed browser).
            using var cancel = new CancellationTokenSource(TimeSpan.FromMinutes(10));
            current = new Op(req.TransactionId, cancel);
            try
            {
                var done = new TaskCompletionSource<byte[]>(TaskCreationOptions.RunContinuationsAsynchronously);
                if (!window.DispatcherQueue.TryEnqueue(async () =>
                {
                    try { done.SetResult(await op(body, req.Hwnd, req.TransactionId, cancel.Token)); }
                    catch (Exception e) { done.SetException(e); }
                })) return HResult.E_UNEXPECTED;
                var reply = done.Task.GetAwaiter().GetResult();
                var p = Marshal.AllocCoTaskMem(reply.Length);
                Marshal.Copy(reply, 0, p, reply.Length);
                Marshal.StructureToPtr(new WebAuthn.OperationResponse { CbEncodedResponse = (uint)reply.Length, PbEncodedResponse = p }, response, false);
                return 0;
            }
            finally
            {
                current = null;
                window.DispatcherQueue.TryEnqueue(() =>
                {
                    // Unless the person brought the window up since: then it's their unlock.
                    if (relock && (raised || !InFront)) model.Lock();
                    relock = raised = false;
                    if (hidden) QuitWhenIdle();
                });
                Volatile.Write(ref busy, 0);
            }
        }
        catch (Exception e)
        {
            return e switch
            {
                COMException c => c.HResult,
                OperationCanceledException => HResult.NTE_USER_CANCELLED,
                PlaintextException.Locked => HResult.NTE_USER_CANCELLED,
                _ => HResult.E_FAIL,
            };
        }
    }

    /// <summary>
    /// Whether Windows hands PRF results on to the site: since the update of October 2026 (webauthn.dll 10.0.26100.9549).
    /// Before it they're dropped, so a new passkey mustn't say it can. 26H1 (28000) counts its updates apart, and nobody
    /// says from which it does, so there it's not claimed.
    /// </summary>
    static readonly bool PassesPrf = FileVersionInfo.GetVersionInfo(Path.Combine(Environment.SystemDirectory, "webauthn.dll")) is var v
        && (v.FileBuildPart == 26100 ? v.FilePrivatePart >= 9549 : v.FileBuildPart > 28000);

    /// <summary>Windows and the browser only say that a passkey couldn't be saved or used, so Plaintext says why. Not when the
    /// person cancelled or Plaintext locked; nor what the site and the browser say themselves (it's saved already, none here).</summary>
    static async Task<byte[]> Explained(string rpId, bool saving, CancellationToken ct, Func<Task<byte[]>> work)
    {
        try { return await work(); }
        catch (Exception e) when (!ct.IsCancellationRequested && e is not (OperationCanceledException or PlaintextException.Locked) && e.HResult is not (HResult.NTE_USER_CANCELLED or HResult.NTE_EXISTS or HResult.NTE_NOT_FOUND))
        {
            // The code is what a bug report needs.
            var error = e is COMException ? Lf("Windows answered with error {code}.", ("code", $"0x{e.HResult:x8}")) : Text.Error(e);
            window.Notify(saving ? Lf("The passkey for {site} wasn't saved. {error}", ("site", rpId), ("error", error)) : Lf("The passkey for {site} didn't work. {error}", ("site", rpId), ("error", error)));
            throw;
        }
    }

    static Task<byte[]> MakeCredential(byte[] body, IntPtr caller, Guid tx, CancellationToken ct)
    {
        var r = Ctap.ParseMakeCredential(body);
        return Explained(r.RpId, true, ct, () => MakeCredential(r, caller, tx, ct));
    }

    static async Task<byte[]> MakeCredential(Ctap.MakeCredential r, IntPtr caller, Guid tx, CancellationToken ct)
    {
        if (!r.Es256) throw new COMException("Only ES256 passkeys.", HResult.NTE_NOT_SUPPORTED);
        // The person is checked first, so a site can't learn which passkeys Plaintext holds without them (as CTAP asks).
        if (!await Open(ct)) await Verify(caller, tx, r.UserName, Lf("Save a passkey for {site}", ("site", r.RpId)), Lf("Save a passkey for {site} as {user}", ("site", r.RpId), ("user", r.UserName)), ct);
        ct.ThrowIfCancellationRequested();
        var mine = await model.Call(c => c.PasskeysFor(r.RpId));
        if (mine.Any(p => r.Exclude.Any(x => x.AsSpan().SequenceEqual(p.CredentialId))))
            throw new COMException("This account already has a passkey here.", HResult.NTE_EXISTS);
        var made = await window.Pipe.Clients.InTurn(async () =>
        {
            ct.ThrowIfCancellationRequested(); // given up on while it waited its turn
            var place = await Place(r, ct);
            // The window goes back only once it's saved: that can lock Plaintext (Auto-lock: Immediately), and the save with it.
            try { return await model.Call(c => c.PasskeyRegister(place, r.RpId, r.RpName, r.UserName, r.UserId, [])); }
            finally { Back(); }
        });
        model.Reload();
        return Ctap.MakeCredentialReply(made.AttestationObject, PassesPrf);
    }

    static Task<byte[]> GetAssertion(byte[] body, IntPtr caller, Guid tx, CancellationToken ct)
    {
        var r = Ctap.ParseGetAssertion(body);
        return Explained(r.RpId, false, ct, () => GetAssertion(r, caller, tx, ct));
    }

    static async Task<byte[]> GetAssertion(Ctap.GetAssertion r, IntPtr caller, Guid tx, CancellationToken ct)
    {
        var unlocked = await Open(ct);
        var found = (await model.Call(c => c.PasskeysFor(r.RpId)))
            .Where(p => r.Allow.Count == 0 || r.Allow.Any(x => x.AsSpan().SequenceEqual(p.CredentialId))).ToList();
        // ponytail: a passkey of an account still locked while another is open isn't found; unlocking it from here needs
        // a way to unlock one account on top of others, which the lock screen doesn't have.
        if (found.Count == 0) throw new COMException("No passkey for this site.", HResult.NTE_NOT_FOUND);
        var p = found.Count == 1 ? found[0] : await Choose(r.RpId, found, ct);
        if (!unlocked) await Verify(caller, tx, p.UserName, Lf("Sign in to {site}", ("site", r.RpId)), Lf("Sign in to {site} as {user}", ("site", r.RpId), ("user", p.UserName)), ct);
        ct.ThrowIfCancellationRequested();
        var a = await model.Call(c => c.PasskeyAssert(p.AccountId, p.VaultId, p.ItemId, r.RpId, p.CredentialId, r.ClientDataHash, PassesPrf ? r.Prf.Salts(p.CredentialId) : []));
        return Ctap.GetAssertionReply(p.CredentialId, a.AuthenticatorData, a.Signature, a.UserHandle, p.UserName, a.Prf);
    }

    /// <summary>
    /// Unlock if locked: with Windows Hello when it's on, else in the window. True when this unlocked, which already
    /// verified the person.
    /// </summary>
    static async Task<bool> Open(CancellationToken ct)
    {
        if (!model.Locked) return false;
        if (!model.Unlocking && model.Store.Hello && model.Store.AnySession() && (model.HelloAvailable || await WindowsHello.Available()))
        {
            var behind = !InFront;
            await model.UnlockWithHello();
            if (!model.Locked) relock = behind; // set before a cancel throws
            ct.ThrowIfCancellationRequested();
            if (!model.Locked) await model.Synced(ct);
            if (!model.Locked) return true;
            // Locked again by that sync (the server ended the session): the password, as if it hadn't opened.
            relock = false;
        }
        // No Windows Hello, it didn't open, or the server had signed it out: the password, in the window.
        window.Raise();
        var unlockedNow = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        void Opened() { if (!model.Locked) unlockedNow.TrySetResult(); }
        model.Changed += Opened;
        try
        {
            using (ct.Register(() => unlockedNow.TrySetCanceled()))
            {
                Opened();
                await unlockedNow.Task;
            }
        }
        finally { model.Changed -= Opened; }
        await model.Synced(ct);
        return true;
    }

    static bool InFront => window.Visible && Native.GetForegroundWindow() == window.Hwnd;

    /// <summary>
    /// Windows Hello through the plugin API, over Plaintext's window when it's in front, else the browser's. Windows makes
    /// the key it signs with when Plaintext is turned on in its Settings; without one, Plaintext asks Windows Hello itself.
    /// </summary>
    static async Task Verify(IntPtr caller, Guid tx, string userName, string what, string whatAs, CancellationToken ct)
    {
        var hwnd = InFront ? window.Hwnd : caller;
        model.External = true; // the prompt taking the focus doesn't lock Plaintext
        try
        {
            var hr = await Task.Run(() => WebAuthn.VerifyUser(hwnd, tx, userName, what), ct);
            if (hr == HResult.NTE_NO_KEY)
            {
                if (!await new WindowsHello(() => hwnd, _ => { }).Confirm(userName.Length > 0 ? whatAs : what)) throw new OperationCanceledException();
                return;
            }
            Check(hr);
        }
        finally { model.External = false; }
    }

    /// <summary>More than one passkey for the site: the person picks one in the window.</summary>
    static async Task<PasskeyInfo> Choose(string rpId, List<PasskeyInfo> found, CancellationToken ct)
    {
        window.Raise();
        raised = true;
        for (var i = 0; i < 100 && window.Content.XamlRoot == null; i++) await Task.Delay(50, ct); // a window just shown
        var list = List(found);
        var d = new ContentDialog
        {
            XamlRoot = window.Content.XamlRoot,
            Title = Lf("Sign in to {site}", ("site", rpId)),
            Content = list,
            PrimaryButtonText = L("Sign in"),
            CloseButtonText = L("Cancel"),

            DefaultButton = ContentDialogButton.Primary,
        }.Localized();
        using (ct.Register(() => window.DispatcherQueue.TryEnqueue(() => d.Hide())))
        {
            if (await d.ShowAsync() != ContentDialogResult.Primary || list.SelectedIndex < 0 || ct.IsCancellationRequested) throw new OperationCanceledException();
        }
        return found[list.SelectedIndex];
    }

    /// <summary>The site's passkeys to pick from, the first one picked.</summary>
    public static ListView List(IReadOnlyList<PasskeyInfo> found)
    {
        var list = new ListView { SelectionMode = ListViewSelectionMode.Single, MaxHeight = 360 };
        foreach (var p in found)
        {
            var who = p.UserName.Length > 0 ? p.UserName : p.Title;
            var row = new ListViewItem { Content = Col(0, T(who, 15), Muted(p.Title, 12)) };
            AutomationProperties.SetName(row, $"{who}, {p.Title}");
            list.Items.Add(row);
        }
        list.SelectedIndex = 0;
        return list;
    }

    /// <summary>
    /// Where a new passkey goes (DESIGN "Where it's saved"), asked in the window: the site's logins and New login, one of
    /// them picked, or any login by a search. The window goes back where it was after a no, else with <see cref="Back"/>.
    /// </summary>
    static async Task<PasskeyPlace> Place(Ctap.MakeCredential r, CancellationToken ct)
    {
        unseen = hidden;
        raised = true;
        var picked = false;
        try
        {
            await window.Pipe.Ready(ct);
            var (d, place) = PlaceDialog(window, r.RpId, r.RpName, r.UserName, r.UserId);
            using (ct.Register(() => window.DispatcherQueue.TryEnqueue(() => d.Hide())))
            {
                if (await d.ShowAsync() != ContentDialogResult.Primary || place() is not { } pick || ct.IsCancellationRequested) throw new OperationCanceledException();
                picked = true;
                return pick;
            }
        }
        finally { if (!picked) Back(); }
    }

    /// <summary>The dialog <see cref="Place"/> shows, and what's picked in it.</summary>
    public static (ContentDialog Dialog, Func<PasskeyPlace?> Pick) PlaceDialog(MainWindow window, string rpId, string rpName, string userName, byte[] userId, string? detail = null)
    {
        var model = window.Model;
        var d = new ContentDialog();
        var search = new TextBox { PlaceholderText = L("Search logins"), CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(search, L("Search logins"));
        // Enter is for the list, not a yes.
        search.KeyDown += (_, e) => e.Handled = e.Key == Windows.System.VirtualKey.Enter;
        var list = new ListView { SelectionMode = ListViewSelectionMode.Single, MaxHeight = 300, MinWidth = 320 };
        AutomationProperties.SetName(list, L("Where to save it"));
        var shared = T("", 13, P.Warn);
        AutomationProperties.SetLiveSetting(shared, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        PasskeyPlace? pick = null;
        var filling = false;
        static bool Same(PasskeyPlace a, PasskeyPlace b) => a.Account == b.Account && a.Vault == b.Vault && a.Item == b.Item;
        void Tell()
        {
            shared.Text = pick is { Others.Length: > 0 } p ? Lf("Everyone in {vault} will be able to use this passkey too: {names}.", ("vault", Text.VaultName(p.VaultName)), ("names", string.Join(", ", p.Others))) : "";
            shared.Visibility = shared.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            d.IsPrimaryButtonEnabled = pick != null;
        }
        ListViewItem Line(PasskeyPlace p)
        {
            var title = p.Item.Length == 0 ? L("New login") : Text.Untitled(p.Title);
            var account = model.Accounts.Length > 1 ? model.Accounts.FirstOrDefault(a => a.Id == p.Account) : null;
            var under = string.Join(" · ", new[] { p.Username, Text.VaultName(p.VaultName), account == null ? "" : Text.AccountLabel(account.Server, account.Username) }.Where(s => s.Length > 0));
            var with = p.Others.Length > 0 ? Lf("Shared with {names}", ("names", string.Join(", ", p.Others))) : null;
            var row = new ListViewItem { Tag = p, Padding = new Thickness(12, 8, 12, 8), Content = Col(0, T(title, 15), Muted(under, 12), with == null ? null : T(with, 12, P.Warn)) };
            AutomationProperties.SetName(row, string.Join(", ", new[] { title, under, with }.Where(s => s != null)));
            return row;
        }
        void Fill()
        {
            var places = model.Core.PasskeyPlaces(rpId, rpName, userName, userId, search.Text).ToList();
            pick ??= places.Find(p => p.Picked);
            // Picked, then searched past: it stays in sight, since Save passkey goes there.
            if (pick != null) { if (places.Find(p => Same(p, pick)) is { } listed) pick = listed; else places.Insert(0, pick); }
            filling = true;
            list.Items.Clear();
            foreach (var p in places) list.Items.Add(Line(p));
            list.SelectedIndex = pick == null ? -1 : places.FindIndex(p => Same(p, pick));
            filling = false;
            Tell();
        }
        list.SelectionChanged += (_, _) =>
        {
            if (filling) return;
            pick = (list.SelectedItem as ListViewItem)?.Tag as PasskeyPlace; // none after a Ctrl+click on the picked one: no Save
            Tell();
        };
        Fill();
        search.TextChanged += (_, _) => Fill();
        d.XamlRoot = window.Content.XamlRoot;
        d.Title = userName.Length > 0 ? Lf("Save a passkey for {user} on {site}?", ("user", userName), ("site", rpId)) : Lf("Save a passkey for {site}?", ("site", rpId));
        var asks = T(detail ?? "");
        asks.Visibility = detail == null ? Visibility.Collapsed : Visibility.Visible;
        d.Content = Col(12, asks, Label(L("Where to save it")), search, list, shared);
        (d.PrimaryButtonText, d.CloseButtonText, d.DefaultButton) = (L("Save passkey"), L("Cancel"), ContentDialogButton.Primary);
        d.Localized();
        return (d, () => pick);
    }

    /// <summary>The window goes back where it was before <see cref="Place"/>.</summary>
    static void Back()
    {
        window.Pipe.Done();
        hidden = unseen;
    }

    /// <summary>Started by Windows and never shown: quit a minute after the last operation, so it doesn't linger unseen.</summary>
    static void QuitWhenIdle()
    {
        var turn = ++quitTurn;
        _ = Later();
        async Task Later()
        {
            await Task.Delay(TimeSpan.FromMinutes(1));
            if (turn != quitTurn || !hidden || window.Visible || Volatile.Read(ref busy) != 0) return;
            if (model.Syncing || model.Running.Count > 0) QuitWhenIdle(); // work still running: after it
            else Application.Current.Exit();
        }
    }

    static bool SignedByWindows(byte[] body, byte[] signature)
    {
        var c = Clsid;
        if (WebAuthn.WebAuthNPluginGetOperationSigningPublicKey(ref c, out var cb, out var pb) < 0 || pb == IntPtr.Zero) return false;
        try
        {
            using var key = System.Security.Cryptography.CngKey.Import(Bytes(pb, cb), CngKeyBlobFormat.GenericPublicBlob);
            var hash = SHA256.HashData(body);
            if (key.AlgorithmGroup == CngAlgorithmGroup.Rsa)
            {
                using var rsa = new RSACng(key);
                return rsa.VerifyHash(hash, signature, HashAlgorithmName.SHA256, RSASignaturePadding.Pss);
            }
            using var ec = new ECDsaCng(key);
            return ec.VerifyHash(hash, signature);
        }
        catch (CryptographicException) { return false; }
        finally { WebAuthn.WebAuthNPluginFreePublicKeyResponse(pb); }
    }

    static byte[] Bytes(IntPtr p, uint n)
    {
        var b = new byte[n];
        if (n > 0) Marshal.Copy(p, b, 0, (int)n);
        return b;
    }

    static void Check(int hr) { if (hr < 0) throw new COMException($"Windows refused (0x{hr:x8}).", hr); }

    /// <summary>The COM object Windows calls.</summary>
    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    sealed class Authenticator : IPluginAuthenticator
    {
        public int MakeCredential(IntPtr request, IntPtr response) => Serve(request, response, Passkeys.MakeCredential);
        public int GetAssertion(IntPtr request, IntPtr response) => Serve(request, response, Passkeys.GetAssertion);

        public int CancelOperation(IntPtr request)
        {
            if (request == IntPtr.Zero) return HResult.E_INVALIDARG;
            var r = Marshal.PtrToStructure<WebAuthn.CancelRequest>(request);
            // ponytail: the cancel's signature isn't checked (what it signs isn't documented); at worst another app cancels a sign-in.
            if (current is not { } c || c.Id != r.TransactionId) return HResult.NTE_NOT_FOUND;
            try { c.Cancel.Cancel(); } catch (ObjectDisposedException) { /* it just ended */ }
            return 0;
        }

        public int GetLockStatus(out int status)
        {
            status = model.Locked ? 0 : 1;
            return 0;
        }
    }

    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    sealed class Factory : Ole.IClassFactory
    {
        public int CreateInstance(IntPtr outer, ref Guid iid, out IntPtr obj)
        {
            obj = IntPtr.Zero;
            if (outer != IntPtr.Zero) return HResult.CLASS_E_NOAGGREGATION;
            var unk = Marshal.GetIUnknownForObject(authenticator);
            try { return Marshal.QueryInterface(unk, in iid, out obj); }
            finally { Marshal.Release(unk); }
        }

        public int LockServer(bool lockIt) => 0;
    }

    public static bool Packaged()
    {
        uint n = 0;
        return Ole.GetCurrentPackageFullName(ref n, null) != Ole.APPMODEL_ERROR_NO_PACKAGE;
    }
}

static class HResult
{
    public const int E_FAIL = unchecked((int)0x80004005), E_INVALIDARG = unchecked((int)0x80070057), E_UNEXPECTED = unchecked((int)0x8000FFFF);
    public const int CLASS_E_NOAGGREGATION = unchecked((int)0x80040110), ERROR_BUSY = unchecked((int)0x800700AA);
    public const int NTE_BAD_SIGNATURE = unchecked((int)0x80090006), NTE_NO_KEY = unchecked((int)0x8009000D), NTE_EXISTS = unchecked((int)0x8009000F), NTE_NOT_FOUND = unchecked((int)0x80090011);
    public const int NTE_NOT_SUPPORTED = unchecked((int)0x80090029), NTE_USER_CANCELLED = unchecked((int)0x80090036);
}

/// <summary>pluginauthenticator.idl's interface, which Windows calls.</summary>
[ComImport, Guid("d26bcf6f-b54c-43ff-9f06-d5bf148625f7"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IPluginAuthenticator
{
    [PreserveSig] int MakeCredential(IntPtr request, IntPtr response);
    [PreserveSig] int GetAssertion(IntPtr request, IntPtr response);
    [PreserveSig] int CancelOperation(IntPtr request);
    [PreserveSig] int GetLockStatus(out int status);
}

static class Ole
{
    public const uint CLSCTX_LOCAL_SERVER = 4, REGCLS_MULTIPLEUSE = 1;
    public const int APPMODEL_ERROR_NO_PACKAGE = 15700;

    [ComImport, Guid("00000001-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IClassFactory
    {
        [PreserveSig] int CreateInstance(IntPtr outer, ref Guid iid, out IntPtr obj);
        [PreserveSig] int LockServer([MarshalAs(UnmanagedType.Bool)] bool lockIt);
    }

    [DllImport("ole32.dll")] public static extern int CoRegisterClassObject(ref Guid clsid, [MarshalAs(UnmanagedType.IUnknown)] object factory, uint context, uint flags, out uint cookie);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern int GetCurrentPackageFullName(ref uint length, char[]? name);
}

/// <summary>webauthn.dll's plugin API (webauthnplugin.h and pluginauthenticator.idl in microsoft/webauthn), x64 layouts.</summary>
static unsafe class WebAuthn
{
    [StructLayout(LayoutKind.Sequential)]
    public struct OperationRequest
    {
        public IntPtr Hwnd;
        public Guid TransactionId;
        public uint CbRequestSignature;
        public IntPtr PbRequestSignature;
        public int RequestType;
        public uint CbEncodedRequest;
        public IntPtr PbEncodedRequest;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct OperationResponse
    {
        public uint CbEncodedResponse;
        public IntPtr PbEncodedResponse;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct CancelRequest
    {
        public Guid TransactionId;
        public uint CbRequestSignature;
        public IntPtr PbRequestSignature;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct AddOptions
    {
        public char* Name;
        public Guid* Clsid;
        public char* RpId;
        public char* LightLogo;
        public char* DarkLogo;
        public uint CbInfo;
        public byte* PbInfo;
        public uint CRpIds;
        public char** RpIds;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct UpdateDetails
    {
        public char* Name;
        public Guid* Clsid;
        public Guid* NewClsid;
        public char* LightLogo;
        public char* DarkLogo;
        public uint CbInfo;
        public byte* PbInfo;
        public uint CRpIds;
        public char** RpIds;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct AddResponse
    {
        public uint CbOpSignPubKey;
        public byte* PbOpSignPubKey;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct CredentialDetails
    {
        public uint CbCredentialId;
        public byte* PbCredentialId;
        public char* RpId;
        public char* RpName;
        public uint CbUserId;
        public byte* PbUserId;
        public char* UserName;
        public char* UserDisplayName;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct UserVerificationRequest
    {
        public IntPtr Hwnd;
        public Guid* TransactionId;
        public char* UserName;
        public char* DisplayHint;
    }

    public sealed record Credential(byte[] Id, string RpId, string RpName, byte[] UserId, string UserName, string UserDisplayName);

    public delegate void StatusCallback(IntPtr context);

    [DllImport("webauthn.dll")] public static extern int WebAuthNPluginGetAuthenticatorState(ref Guid clsid, out int state);
    [DllImport("webauthn.dll")] static extern int WebAuthNPluginAddAuthenticator(AddOptions* options, AddResponse** response);
    [DllImport("webauthn.dll")] static extern int WebAuthNPluginUpdateAuthenticatorDetails(UpdateDetails* details);
    [DllImport("webauthn.dll")] static extern void WebAuthNPluginFreeAddAuthenticatorResponse(AddResponse* response);
    [DllImport("webauthn.dll")] public static extern int WebAuthNPluginRemoveAuthenticator(ref Guid clsid);
    [DllImport("webauthn.dll")] static extern int WebAuthNPluginAuthenticatorAddCredentials(ref Guid clsid, uint count, CredentialDetails* details);
    [DllImport("webauthn.dll")] static extern int WebAuthNPluginAuthenticatorRemoveCredentials(ref Guid clsid, uint count, CredentialDetails* details);
    [DllImport("webauthn.dll")] static extern int WebAuthNPluginAuthenticatorGetAllCredentials(ref Guid clsid, out uint count, out CredentialDetails* details);
    [DllImport("webauthn.dll")] static extern void WebAuthNPluginAuthenticatorFreeCredentialDetailsArray(uint count, CredentialDetails* details);
    [DllImport("webauthn.dll")] static extern int WebAuthNPluginPerformUserVerification(UserVerificationRequest* request, out uint cbResponse, out IntPtr pbResponse);
    [DllImport("webauthn.dll")] static extern void WebAuthNPluginFreeUserVerificationResponse(IntPtr response);
    [DllImport("webauthn.dll")] public static extern int WebAuthNPluginGetOperationSigningPublicKey(ref Guid clsid, out uint cb, out IntPtr pb);
    [DllImport("webauthn.dll")] public static extern void WebAuthNPluginFreePublicKeyResponse(IntPtr pb);
    [DllImport("webauthn.dll")] public static extern int WebAuthNPluginRegisterStatusChangeCallback(StatusCallback callback, IntPtr context, ref Guid clsid, out uint cookie);

    public static int Add(string name, Guid clsid, string rpId, string logoSvgBase64, byte[] info)
    {
        fixed (char* n = name, rp = rpId, logo = logoSvgBase64)
        fixed (byte* i = info)
        {
            var o = new AddOptions { Name = n, Clsid = &clsid, RpId = rp, LightLogo = logo, DarkLogo = logo, CbInfo = (uint)info.Length, PbInfo = i };
            AddResponse* r = null;
            var hr = WebAuthNPluginAddAuthenticator(&o, &r);
            WebAuthNPluginFreeAddAuthenticatorResponse(r);
            return hr;
        }
    }

    public static int Update(string name, Guid clsid, string logoSvgBase64, byte[] info)
    {
        fixed (char* n = name, logo = logoSvgBase64)
        fixed (byte* i = info)
        {
            var o = new UpdateDetails { Name = n, Clsid = &clsid, NewClsid = &clsid, LightLogo = logo, DarkLogo = logo, CbInfo = (uint)info.Length, PbInfo = i };
            return WebAuthNPluginUpdateAuthenticatorDetails(&o);
        }
    }

    public static int VerifyUser(IntPtr hwnd, Guid tx, string userName, string hint)
    {
        fixed (char* u = userName, h = hint)
        {
            var r = new UserVerificationRequest { Hwnd = hwnd, TransactionId = &tx, UserName = u, DisplayHint = h };
            var hr = WebAuthNPluginPerformUserVerification(&r, out _, out var p);
            WebAuthNPluginFreeUserVerificationResponse(p);
            return hr;
        }
    }

    public static int AddCredentials(Guid clsid, List<Credential> list) => WithDetails(list, (n, d) => WebAuthNPluginAuthenticatorAddCredentials(ref clsid, n, d));
    public static int RemoveCredentials(Guid clsid, List<Credential> list) => WithDetails(list, (n, d) => WebAuthNPluginAuthenticatorRemoveCredentials(ref clsid, n, d));

    delegate int DetailsCall(uint count, CredentialDetails* details);

    /// <summary>Lay <paramref name="list"/> out as the C array, pinned for the call.</summary>
    static int WithDetails(List<Credential> list, DetailsCall call)
    {
        var pins = new List<GCHandle>();
        IntPtr Pin(object o) { var h = GCHandle.Alloc(o, GCHandleType.Pinned); pins.Add(h); return h.AddrOfPinnedObject(); }
        try
        {
            var details = new CredentialDetails[list.Count];
            for (var i = 0; i < list.Count; i++)
            {
                var c = list[i];
                details[i] = new CredentialDetails
                {
                    CbCredentialId = (uint)c.Id.Length, PbCredentialId = (byte*)Pin(c.Id),
                    RpId = (char*)Pin((c.RpId + "\0").ToCharArray()), RpName = (char*)Pin((c.RpName + "\0").ToCharArray()),
                    CbUserId = (uint)c.UserId.Length, PbUserId = (byte*)Pin(c.UserId),
                    UserName = (char*)Pin((c.UserName + "\0").ToCharArray()), UserDisplayName = (char*)Pin((c.UserDisplayName + "\0").ToCharArray()),
                };
            }
            fixed (CredentialDetails* d = details) return call((uint)details.Length, d);
        }
        finally { foreach (var h in pins) h.Free(); }
    }

    /// <summary>What Windows lists for <paramref name="clsid"/>, copied out.</summary>
    public static List<Credential> ListedCredentials(Guid clsid)
    {
        var hr = WebAuthNPluginAuthenticatorGetAllCredentials(ref clsid, out var n, out var d);
        if (hr == HResult.NTE_NOT_FOUND || hr >= 0 && d == null) return [];
        if (hr < 0) throw new COMException("Windows' list of passkeys couldn't be read.", hr);
        try
        {
            var items = new List<Credential>();
            for (var i = 0; i < n; i++)
            {
                var c = d[i];
                items.Add(new Credential(new Span<byte>(c.PbCredentialId, (int)c.CbCredentialId).ToArray(), new string(c.RpId), new string(c.RpName),
                    new Span<byte>(c.PbUserId, (int)c.CbUserId).ToArray(), new string(c.UserName), new string(c.UserDisplayName)));
            }
            return items;
        }
        finally { WebAuthNPluginAuthenticatorFreeCredentialDetailsArray(n, d); }
    }

}
