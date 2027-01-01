using System.Security.Cryptography;
using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>An item template someone made, with the vault it's in (DESIGN "Item templates").</summary>
sealed record OwnTemplate(VaultInfo Vault, TemplateData Template)
{
    public bool CanEdit => Vault.Role is Role.Writer or Role.Owner;
}

/// <summary>Windows Hello: one prompt gives the key that opens every stored session.</summary>
internal interface IHello
{
    /// <summary>
    /// Ask Windows Hello and return the 32-byte key its signature gives, the same every time for this Windows user;
    /// null when the person cancelled. <paramref name="create"/> makes the Hello key the first time.
    /// </summary>
    Task<byte[]?> Key(bool create);
    /// <summary>A yes/no check that the person at the PC is its owner (face, fingerprint or PIN), opening nothing.</summary>
    /// <summary>Asks; a no once <paramref name="ct"/> is cancelled, also where Windows leaves its prompt up.</summary>
    Task<bool> Confirm(string message, CancellationToken ct = default);
    /// <summary>Remove the Hello key, so nothing sealed under it opens again.</summary>
    Task Delete();
}

/// <summary>A FIDO2 security key, asked through Windows (webauthn.dll in the app, a software key in tests).</summary>
internal interface ISecurityKey
{
    /// <summary>A new credential for <paramref name="r"/>, none of <paramref name="exclude"/>: its authenticatorData.</summary>
    Task<byte[]> Register(SigninKeyRequest r, IReadOnlyList<byte[]> exclude);
    /// <summary>That credential's answer to <paramref name="p"/>: authenticatorData and signature.</summary>
    Task<(byte[] AuthData, byte[] Signature)> Prove(string rpId, SigninKeyProof p);
    /// <summary>An answer to a waiting sign-in from whichever of its credentials the key holds: that credential, authenticatorData and signature.</summary>
    Task<(byte[] Id, byte[] AuthData, byte[] Signature)> SignIn(PendingKeyRequest r);
}

/// <summary>The system clipboard.</summary>
internal interface IClipboard
{
    /// <summary>Put <paramref name="text"/> there; a sensitive copy stays out of clipboard history and cloud sync.</summary>
    void Copy(string text, bool sensitive);
    /// <summary>Clear it, unless something else was copied since Plaintext's copy.</summary>
    void ClearIfOurs();
}

/// <summary>Points at one item of one account.</summary>
internal sealed record ItemRef(string Account, string Vault, string Item)
{
    public string Key => $"{Account}/{Vault}/{Item}";
}

/// <summary>What the item list shows.</summary>
internal abstract record Filter
{
    public sealed record All : Filter;
    public sealed record Favorites : Filter;
    /// <summary>What's near this PC (DESIGN "Locations and Nearby").</summary>
    public sealed record Nearby : Filter;
    public sealed record Archive : Filter;
    public sealed record Trash : Filter;
    public sealed record Vault(string Account, string Id) : Filter;
    /// <summary>Every item of one kind (the sidebar's Logins, Secure Notes…), outside Archive.</summary>
    public sealed record Kind(string Id) : Filter;
    /// <summary>Every item with one tag, outside Archive.</summary>
    public sealed record Tag(string Name) : Filter;
}

/// <summary>A position: degrees, and how far off it may be in meters.</summary>
internal sealed record Position(double Lat, double Lon, double Accuracy);

/// <summary>How asking where this PC is stands.</summary>
internal enum Fix { Looking, Denied, Failed, Found }

/// <summary><paramref name="Long"/>: a sentence to read and act on (Send feedback's), shown as long as an undo.</summary>
internal sealed record Toast(string Message, Action? Undo, long Id, bool Long = false);

/// <summary>How a batch move to vault <paramref name="Name"/> went: moved, already there, and the ones that failed ("title: why").</summary>
internal sealed record MoveOutcome(string Name, int Moved, int Skipped, string[] Failed);

/// <summary>
/// The app's state, one per process. Rust holds the keys and the vaults; this keeps the lists the window draws, re-read
/// after every change, and raises <see cref="Changed"/>. Its calls into Rust block, so they run on the thread pool and
/// come back to the caller's thread (the UI thread in the app).
/// </summary>
internal sealed partial class Model
{
    public readonly PlaintextApp Core;
    public readonly Store Store;
    readonly IHello hello;
    readonly IClipboard clipboard;

    public Model(string dir, string device, IProtector protector, IHello hello, IClipboard clipboard)
    {
        Store = new Store(dir, protector);
        OpenDir = Path.Combine(Path.GetFullPath(dir), "open");
        WipeOpened(); // left over if Plaintext was killed while unlocked (one an app still holds is tried again)
        Core = new PlaintextApp(Directory.CreateDirectory(Path.Combine(dir, "data")).FullName, device);
        Core.SetSiteIcons(Store.SiteIcons); // off in Rust until the app says
        Ffi.SetNewLoginsExact(Store.NewExact);
        this.hello = hello;
        this.clipboard = clipboard;
        Known = Store.Known;
        if (Store.MovedAside != null)
            Warn(Lf("Plaintext's settings file was damaged, so it starts afresh. The old file is kept as {file} in {folder}.", ("file", Path.GetFileName(Store.MovedAside)), ("folder", Path.GetDirectoryName(Store.MovedAside))));
    }

    /// <summary>Something on screen may have changed.</summary>
    public event Action? Changed;
    /// <summary>One of an item's values was copied from the main window, and *Minimize after copying* is on.</summary>
    public event Action? ValueCopied;
    public void Notify() => Changed?.Invoke();

    public IReadOnlyList<KnownAccount> Known { get; private set; }
    public AccountInfo[] Accounts { get; private set; } = [];
    public bool Locked { get; private set; } = true;
    public bool Unlocking { get; private set; }
    /// <summary>A sign-in waiting for the account's security key: the server's approval page.</summary>
    public string? KeyPage { get; set; }
    /// <summary>The waiting sign-in's account refuses the approval page (read with <see cref="KeyPage"/>: the core lets go of it while a finish runs).</summary>
    public bool KeyDirectOnly { get; set; }
    Action<LoginResult>? afterKey;

    public VaultInfo[] Vaults { get; private set; } = [];
    public ItemSummary[] Items { get; private set; } = [];
    public WatchItem[] Watch { get; private set; } = [];
    /// <summary>Items with a Watchtower finding dismissed, which would show otherwise (their <c>Findings</c> are the dismissed ones).</summary>
    public WatchItem[] Dismissed { get; private set; } = [];
    /// <summary>Items that look like copies of each other, a group in one vault each.</summary>
    public DuplicateGroup[] Duplicates { get; private set; } = [];
    /// <summary>Passwords more than one item has, each with its items, in any vault.</summary>
    public ReusedGroup[] Reused { get; private set; } = [];
    /// <summary>The list of breached sites is here, so <see cref="Watch"/> knows of them.</summary>
    public bool SitesKnown { get; private set; }
    /// <summary>Passwords found in breaches, by <see cref="ItemRef.Key"/>, once Watchtower's check ran.</summary>
    public IReadOnlyDictionary<string, ulong> Breached { get; private set; } = new Dictionary<string, ulong>();
    /// <summary><see cref="Breached"/> is a finished check's (none found is a result too), so Watchtower needn't check again.</summary>
    public bool BreachChecked { get; private set; }
    public bool BreachChecking { get; private set; }
    /// <summary>Why the last breach check didn't finish: its count would be wrong, so Watchtower says this instead.</summary>
    public string? BreachError { get; private set; }
    public Filter Filter { get; private set; } = new Filter.All();
    public string Query { get; private set; } = "";
    public string? Banner { get; private set; }
    public Toast? Toast { get; private set; }
    public bool Syncing { get; private set; }
    /// <summary>A sync asked for by hand (F5, Sync now) is running: the list says <i>Syncing…</i> over a bar.</summary>
    public bool SyncingAsked => Syncing && syncAsked;
    /// <summary>When the running (or last) sync began.</summary>
    public DateTime SyncStarted => lastSync;
    /// <summary>Bumped on every reload, so views reading Rust directly (item detail) re-read too.</summary>
    public int Version { get; private set; }
    /// <summary>First run, between signup (or sign-in) and the end of onboarding.</summary>
    public bool Onboarding { get; private set; }
    /// <summary>Windows Hello is set up on this PC (a PIN at least); read once at start.</summary>
    public bool HelloAvailable { get; set; }
    /// <summary>The lock screen's owner check passed and no lock has happened since: adding an account from there may open the app.</summary>
    public bool OwnerChecked { get; private set; }

    /// <summary>The last warning: while the banner still shows it, it isn't replaced.</summary>
    string? warned;
    int problemTurn;
    /// <summary>An account added while unlocked whose onboarding hasn't finished.</summary>
    (string Id, UnlockData? Unlock)? pending;
    /// <summary>Bumped by every lock that does something; an unlock or signup that sees it change gives up.</summary>
    int epoch;
    /// <summary>Changes with every lock: something unlocked in one epoch is locked in the next.</summary>
    public int Epoch => epoch;
    int opening;
    DateTime lastTouch = DateTime.UtcNow;
    CancellationTokenSource? idle;
    /// <summary>The Hello key while unlocked with it, so an account added meanwhile is sealed without asking again.</summary>
    byte[]? helloKey;
    long clearAt;
    long toastId;

    /// <summary>Run a blocking Rust call off the UI thread.</summary>
    public Task<T> Call<T>(Func<PlaintextApp, T> work) => Task.Run(() => work(Core));
    public Task Call(Action<PlaintextApp> work) => Task.Run(() => work(Core));

    /// <summary>Work a click started, by what it works on: the window shows progress until it ends.</summary>
    public readonly HashSet<string> Running = [];
    readonly Dictionary<string, DateTime> started = [];

    /// <summary>When <paramref name="key"/>'s work began, so a button drawn again while it runs keeps its 150 ms (UI.md "Loading").</summary>
    public DateTime Started(string key) => started.TryGetValue(key, out var t) ? t : DateTime.UtcNow;

    /// <summary>Run <paramref name="work"/> as <paramref name="key"/>, showing its error; the same key again is ignored until it ends.</summary>
    public async void Act(string key, Func<Task> work)
    {
        if (!Running.Add(key)) return;
        started[key] = DateTime.UtcNow;
        Notify();
        try { await work(); }
        catch (Exception e) { Show(e); }
        finally { Running.Remove(key); started.Remove(key); Notify(); }
    }

    // ----- The banner and toasts -----

    /// <summary><paramref name="e"/> on the banner, with <paramref name="then"/> after it.</summary>
    public void Show(Exception e, string? then = null)
    {
        if (e is OperationCanceledException) return;
        if (e is PlaintextException.SignedOut) Reload();
        // Work a lock cut short: the lock screen says nothing about it.
        if (e is PlaintextException.Locked && Locked) return;
        Say(string.Join(" ", new[] { Text.Error(e), then }.Where(s => !string.IsNullOrEmpty(s))));
    }

    bool WarningUp => warned != null && Banner?.StartsWith(warned) == true;
    string AfterWarning(string text) => WarningUp ? (warned!.Contains(text) ? warned! : $"{warned} {text}") : text;

    /// <summary>An error or note for the banner, after a warning still up.</summary>
    public void Say(string text) { Banner = AfterWarning(text); Notify(); }

    /// <summary>A warning the person must see: sync problems wait until it's dismissed.</summary>
    public void Warn(string text) { Banner = AfterWarning(text); warned = Banner; Notify(); }

    public void DismissBanner()
    {
        var held = WarningUp;
        Banner = null;
        if (held) ShowProblems();
        Notify();
    }

    /// <summary>
    /// A toast, unless the lock screen is up (work that ended after a lock): nothing shows over it. First run and the
    /// lock screen's sign-in still get theirs ("Emergency Kit copied", or that the copy failed), and so does what the
    /// person just asked for there (<paramref name="asked"/>: Send feedback).
    /// </summary>
    public void Flash(string text, Action? undo = null, bool asked = false, bool @long = false) { if (!MayAdd && !asked) return; Toast = new Toast(text, undo, ++toastId, @long); Notify(); }
    public void DismissToast(long id) { if (Toast?.Id == id) { Toast = null; Notify(); } }

    public static string CopyFailed => L("Couldn't copy. Another app is using the clipboard, so try again.");

    /// <summary>
    /// Copy <paramref name="text"/>; a secret is kept out of clipboard history and cleared after the set time. False
    /// when the clipboard didn't take it (the toast says so).
    /// </summary>
    public bool Copy(string text, string what, bool sensitive = true)
    {
        try { clipboard.Copy(text, sensitive); }
        catch (Exception)
        {
            // Another app (a clipboard manager, a remote desktop) holds the clipboard for a moment.
            Flash(CopyFailed);
            return false;
        }
        Flash(Lf("{label} copied", ("label", what)));
        var seconds = Store.ClipboardSeconds;
        if (!sensitive || seconds <= 0) return true;
        var at = DateTime.UtcNow.Ticks;
        clearAt = at;
        _ = ClearLater(at, seconds);
        return true;
    }

    /// <summary>
    /// Copy one of an item's values with a copy button, menu or shortcut: with *Minimize after copying* on, the window
    /// then goes, so the person can paste at once. (A press on the field itself, a code, a key, a link, or Quick Access,
    /// which closes by itself: <see cref="Copy"/>.)
    /// </summary>
    public bool CopyValue(string text, string what, bool sensitive = true)
    {
        if (!Copy(text, what, sensitive)) return false;
        if (Store.MinimizeAfterCopy) ValueCopied?.Invoke();
        return true;
    }

    async Task ClearLater(long at, int seconds)
    {
        await Task.Delay(TimeSpan.FromSeconds(seconds));
        if (clearAt == at) ClearClipboard();
    }

    /// <summary>Clear a copied secret now (the time ran out, a lock, the window closing).</summary>
    public void ClearClipboard()
    {
        if (clearAt == 0) return;
        try { clipboard.ClearIfOurs(); clearAt = 0; }
        catch (Exception)
        {
            // Another app holds the clipboard for a moment: again in a second (one retry loop at a time).
            if (retrying) return;
            retrying = true;
            _ = Retry();
        }
    }

    bool retrying;

    async Task Retry()
    {
        await Task.Delay(TimeSpan.FromSeconds(1));
        retrying = false;
        ClearClipboard(); // whatever secret is pending now, a newer copy's included
    }

    // ----- Accounts -----

    public KnownAccount? KnownAccount(string id) => Known.FirstOrDefault(k => k.Id == id);
    public AccountInfo? Account(string id) => Accounts.FirstOrDefault(a => a.Id == id);
    public IEnumerable<KnownAccount> LockedAccounts => Known.Where(k => Accounts.All(a => a.Id != k.Id));

    /// <summary>
    /// A settings write that may fail (a full disk) without stopping what comes after it. The store keeps the value in
    /// memory either way, and the next write that works saves it.
    /// </summary>
    static bool Saved(Action write)
    {
        try { write(); return true; }
        catch (Exception) { return false; }
    }

    /// <summary>Right after signup or sign-in, before the Emergency Kit is on screen: keep the account and its Secret Key.</summary>
    public void Remember(AccountInfo info, string secretKey, UnlockData? unlock)
    {
        var k = new KnownAccount(info.Id, info.Server, info.Username);
        if (Known.Count == 0) Onboarding = true;
        pending = (info.Id, unlock);
        // Same name on the same server: an old account of a reset server is gone.
        var old = Known.Where(x => x.Id != k.Id && x.Name == k.Name).ToList();
        Known = (KnownAccount[])[.. Known.Where(x => x.Id != k.Id && x.Name != k.Name), k];
        // The account exists on the server now: a failed write (a full disk) still leaves the kit step to show.
        var saved = Saved(() => Store.Known = Known);
        foreach (var o in old) { inbox.Remove(o.Id); approvals.Remove(o.Id); saved &= Saved(() => Store.Forget(o.Id)); }
        saved &= Saved(() => Store.SaveSecretKey(info.Id, secretKey));
        if (unlock != null) saved &= Saved(() => RecordSession(info.Id, Ffi.SessionId(unlock.Token)));
        if (!saved) Warn(Lf("This PC couldn't store the Secret Key of {name}. Keep its Emergency Kit: you'll need it to sign in here again.", ("name", k.Name)));
        Notify();
    }

    /// <summary>Signup or sign-in that keeps the Secret Key of an account that now exists, even if a lock comes meanwhile.</summary>
    public async Task<T> AddAccount<T>(Func<PlaintextApp, T> work, Func<T, (AccountInfo, string, UnlockData?)> parts)
    {
        if (!MayAdd) throw new UserError(L("Plaintext locked. Unlock it first, then add the account."));
        var e = epoch;
        var r = await Call(work);
        var (info, sk, u) = parts(r);
        Remember(info, sk, u);
        if (epoch != e)
        {
            AbandonSetup();
            if (Locked) Core.Lock(!SessionsStored); else Reload();
        }
        return r;
    }

    /// <summary>First run, unlocked, or the owner's check on the lock screen with no lock since.</summary>
    public bool MayAdd => Known.Count == 0 || Onboarding || !Locked || OwnerChecked;

    /// <summary>Windows Hello's yes/no check that the PC's owner is there, showing <paramref name="message"/>.</summary>
    public Task<bool> Verify(string message, CancellationToken ct = default) => hello.Confirm(message, ct);

    /// <summary>The lock screen's "Sign in with your Emergency Kit": Windows Hello confirms the PC's owner first.</summary>
    public async Task<bool> ConfirmOwner()
    {
        if (!await hello.Confirm(L("Confirm it's you to add an account"))) return false;
        OwnerChecked = true;
        Touch();
        WatchIdle();
        Notify();
        return true;
    }

    /// <summary>The lock screen's sign-in closed: an account it added but didn't finish is kept, closed, as a lock would.</summary>
    public void EndOwnerCheck() { if (Locked && OwnerChecked) Lock(); }

    /// <summary>
    /// Onboarding is done: open the account, sealing its session for Windows Hello when <paramref name="useHello"/>.
    /// Without <paramref name="unlock"/> (signup made the account, but signing in right after failed) it stays locked
    /// and opens with its password. False when a lock meanwhile closed the screen that added it.
    /// </summary>
    public async Task<bool> Added(AccountInfo info, UnlockData? unlock, string secretKey, bool useHello)
    {
        var e = epoch;
        Remember(info, secretKey, unlock);
        var mine = pending != null;
        if (!MayAdd) { AbandonSetup(); return false; }
        pending = null;
        Saved(() => Store.Hello = useHello); // kept in memory either way
        if (unlock != null && mine) EndReplaced(info.Id, Ffi.SessionId(unlock.Token));
        if (unlock != null && mine && useHello && HelloAvailable)
        {
            opening++;
            try { await Seal(info.Id, unlock, create: true); }
            finally { opening--; }
        }
        if (epoch != e) { Onboarding = false; Notify(); return false; }
        OwnerChecked = false;
        Onboarding = false;
        if (unlock != null) Unlocked();
        Notify();
        return true;
    }

    /// <summary>An added account's onboarding ended early (a lock on the kit step, say).</summary>
    public void AbandonSetup()
    {
        if (pending is not var (id, _)) return;
        pending = null;
        if (KnownAccount(id) is { } k) Warn(Lf("{name} was added. Save its Emergency Kit from Settings → {username}.", ("name", k.Name), ("username", k.Username)));
    }

    /// <summary>A lock leaves Windows Hello's sessions open on the server, so the next unlock needs no password.</summary>
    bool SessionsStored => Store.Hello && HelloAvailable && Store.AnySession();
    /// <summary>A lock leaves the open sessions running on the server (Windows Hello keeps them).</summary>
    public bool KeepsSessions => SessionsStored;

    /// <summary>
    /// Seal <paramref name="u"/> for Windows Hello, asking Hello for its key unless it's at hand. False when the person
    /// cancelled or it failed; the password still works either way.
    /// </summary>
    async Task<bool> Seal(string account, UnlockData u, bool create)
    {
        try
        {
            var key = helloKey ?? await hello.Key(create);
            if (key == null)
            {
                Say(L("Windows Hello didn't confirm it's you, so use your password to unlock for now. Turn Windows Hello on again in Settings → Security."));
                return false;
            }
            helloKey = key;
            // Not for an account signed out meanwhile, nor with Hello turned off meanwhile.
            if (!Store.Hello || KnownAccount(account) == null) return false;
            Store.SaveSession(account, u, key);
            return true;
        }
        catch (Exception)
        {
            Saved(() => Store.ForgetSession(account));
            Warn(L("This PC couldn't set up unlocking with Windows Hello, so use your password for now. Try turning it off and on again in Settings → Security."));
            return false;
        }
    }

    /// <summary>
    /// This PC's sessions of each account are kept by id. A new one ends those it replaces, which nothing could log out
    /// otherwise; the one Windows Hello keeps isn't among them. Ids it couldn't end yet are tried again with the next one.
    /// </summary>
    void EndReplaced(string account, string newId)
    {
        var old = RecordSession(account, newId);
        if (old.Count == 0) return;
        _ = Task.Run(() =>
        {
            var left = old.Where(sid => { try { Core.EndOwnSession(account, sid); return false; } catch (Exception) { return true; } }).ToList();
            if (KnownAccount(account) == null || Store.SessionIds(account).LastOrDefault() != newId) return;
            Saved(() => Store.SaveSessionIds(account, (string[])[.. left, newId]));
        });
    }

    /// <summary>Keeps <paramref name="newId"/> as the account's newest session; returns the earlier ones.</summary>
    List<string> RecordSession(string account, string newId)
    {
        // ponytail: the 20 newest; older ones lapse with the server's 30-day session expiry.
        var hold = Store.HelloSessionId(account);
        var old = Store.SessionIds(account).Where(x => x != newId && x != hold).TakeLast(20).ToList();
        // A failed write (a full disk) keeps them in memory, and mustn't stop the unlock or sign-in that called this.
        Saved(() => Store.SaveSessionIds(account, (string[])[.. old, newId]));
        return old;
    }

    /// <summary>Settings → Security's switch: seal every open account for Windows Hello, or forget them all.</summary>
    public void HelloChanged(bool on) => Act(HelloWork, async () =>
    {
        Store.Hello = on;
        if (!on)
        {
            Store.ForgetAllSessions();
            Wipe(ref helloKey);
            await hello.Delete();
            return;
        }
        foreach (var a in Accounts)
        {
            var u = await Call(c => c.UnlockData(a.Id));
            try { if (!await Seal(a.Id, u, create: true)) { Store.Hello = false; return; } }
            finally { CryptographicOperations.ZeroMemory(u.AccountKey); }
        }
    });

    public const string HelloWork = "hello";

    /// <summary>
    /// When a Windows Hello prompt last opened or closed, from the lock screen or Quick Access: the lock screen's own
    /// prompt waits a few seconds after it, so a cancelled prompt isn't followed by another as the window comes back.
    /// </summary>
    public DateTime HelloAsked { get; set; }

    /// <summary>The lock screen's Windows Hello button: one prompt opens every account with a stored session.</summary>
    public async Task UnlockWithHello()
    {
        if (!Locked || Unlocking) return;
        HelloAsked = DateTime.UtcNow;
        Unlocking = true;
        Notify();
        var e = epoch;
        opening++;
        byte[]? key = null;
        try
        {
            void Reset()
            {
                // No Hello key: Windows Hello was reset (a new PIN, say), or the other build sealed these (the MSIX and the
                // zip are different apps to Windows, which can each get a Hello key of their own). They never open here.
                foreach (var k in Known) Saved(() => Store.ForgetSession(k.Id));
                Say(L("Enter your password once to turn unlocking with Windows Hello back on. That's needed after Windows Hello is set up again, or after switching between the installed and the portable Plaintext."));
            }
            try { key = await hello.Key(create: false); }
            catch (CryptographicException) { Reset(); return; }
            if (key == null) return;
            var errors = new List<string>();
            var opened = 0;
            var keyWorks = false; // a session opened with it, so it isn't a reset Windows Hello's old key
            var unopened = new List<KnownAccount>();
            foreach (var k in Known)
            {
                if (epoch != e) break;
                if (Account(k.Id) != null) continue;
                UnlockData? u;
                try { u = Store.Session(k.Id, key); }
                // The key doesn't open it: a reset Windows Hello, unless another session opens (decided after the loop).
                catch (CryptographicException) { unopened.Add(k); continue; }
                catch (Exception x) when (x is FormatException or KeyNotFoundException or System.Text.Json.JsonException)
                {
                    // Only this account's stored session is damaged: the others still open.
                    Saved(() => Store.ForgetSession(k.Id));
                    errors.Add(Lf("{name} couldn't open with Windows Hello. Enter its password to turn it back on.", ("name", k.Name)));
                    continue;
                }
                if (u == null) continue;
                keyWorks = true;
                try
                {
                    // From this PC's copies: the sync after the unlock checks the session with the server.
                    await Call(c => c.ResumeLocal(k.Server, u));
                    opened++;
                }
                catch (PlaintextException.SignedOut)
                {
                    Saved(() => Store.ForgetSession(k.Id));
                    errors.Add(Lf("{name} was signed out. Enter its password to sign in again.", ("name", k.Name)));
                }
                catch (Exception x) { errors.Add(Text.Error(x)); }
                finally { CryptographicOperations.ZeroMemory(u.AccountKey); }
            }
            if (unopened.Count > 0 && !keyWorks)
            {
                Wipe(ref key);
                Reset();
                return;
            }
            foreach (var k in unopened)
            {
                // Sealed under another key (one from before a Windows Hello reset) or damaged: only that one is dropped.
                Saved(() => Store.ForgetSession(k.Id));
                errors.Add(Lf("{name} couldn't open with Windows Hello. Enter its password to turn it back on.", ("name", k.Name)));
            }
            if (opened == 0)
            {
                // Nothing opened: the key isn't kept, and the lock screen says why.
                Wipe(ref key);
                if (epoch != e) return;
                if (errors.Count > 0) Banner = AfterWarning(errors[0]);
                else Say(L("Nothing here opens with Windows Hello yet. Enter your password once to turn it on."));
                return;
            }
            helloKey = key;
            // Locked again while opening, and still locked: stay that way.
            if (epoch != e && Locked) { Core.Lock(!SessionsStored); Wipe(ref helloKey); return; }
            Unlocking = false;
            Reload();
            if (Accounts.Length > 0) Unlocked();
            Banner = errors.Count > 0 ? AfterWarning(errors[0]) : WarningUp ? Banner : null;
        }
        catch (Exception x)
        {
            if (!ReferenceEquals(key, helloKey)) Wipe(ref key);
            Show(x);
        }
        finally
        {
            opening--;
            Unlocking = false;
            HelloAsked = DateTime.UtcNow;
            Notify();
        }
    }

    /// <summary>Unlock one account with its password; the Secret Key is kept on this PC.</summary>
    public async Task Unlock(KnownAccount k, string password)
    {
        var sk = Store.SecretKey(k.Id) ?? throw new UserError(LostKey);
        var e = epoch;
        opening++;
        LoginResult r;
        try { r = await Call(c => c.Login(k.Server, sk, password)); }
        catch (PlaintextException.KeyNeeded)
        {
            KeyPage = Core.PendingKeyPage();
            KeyDirectOnly = Core.PendingDirectOnly();
            afterKey = res => _ = AfterPassword(k, res, e);
            Notify();
            throw;
        }
        finally { opening--; }
        await AfterPassword(k, r, e);
    }

    async Task AfterPassword(KnownAccount k, LoginResult r, int e)
    {
        EndReplaced(k.Id, Ffi.SessionId(r.Unlock.Token));
        if (epoch != e && Locked) { Core.Lock(!SessionsStored); return; }
        Unlocked();
        // Hello is on but this account has no session for it (Hello was reset, or the server signed it out): one prompt
        // turns it back on.
        if (Store.Hello && HelloAvailable && !Store.HasSession(k.Id)) await Seal(k.Id, r.Unlock, create: true);
    }

    /// <summary>
    /// Ask the security key for the waiting sign-in itself (DESIGN "Signing in with a security key"), as the CLI does:
    /// how to finish it with the key's answer, for <see cref="FinishUnlock"/> or <see cref="AddAccount"/>. This PC isn't
    /// asked for the key again afterwards.
    /// </summary>
    public async Task<Func<PlaintextApp, LoginResult>> AskKey(ISecurityKey key)
    {
        var (id, authData, signature) = await key.SignIn(Core.PendingKeyRequest());
        return c => c.FinishLoginWithKey(id, authData, signature, null);
    }

    /// <summary>Finish an unlock that needed the security key: with its answer (<see cref="AskKey"/>), once the approval page has one, or with a recovery code.</summary>
    public async Task FinishUnlock(Func<PlaintextApp, LoginResult> how)
    {
        var e = epoch;
        // This sign-in's own follow-up, taken before the server answers: Back may cancel the step meanwhile (the account
        // still opens and keeps its session), or another account's unlock may wait for its key by then (left alone).
        var after = afterKey;
        LoginResult r;
        // Counted as opening, so a lock meanwhile goes through (and moves the epoch).
        opening++;
        try { r = await Call(how); }
        finally { opening--; }
        // Locked meanwhile: what just opened in Rust closes again.
        if ((epoch != e && Locked) || after == null) { if (Locked) Core.Lock(!SessionsStored); return; }
        if (afterKey == after) { KeyPage = null; afterKey = null; }
        after(r);
        Notify();
    }

    public void CancelKeyStep()
    {
        Approving = false;
        Core.CancelLogin();
        KeyPage = null;
        afterKey = null;
        Notify();
    }

    void Unlocked()
    {
        Locked = false;
        Touch();
        Reload();
        WatchIdle();
        SyncAll();
        // In place of the lock screen's "unlock it for a note".
        if (heldWarning is var (account, text) && Account(account) != null) { heldWarning = null; Banner = null; warned = null; Warn(Lookup(text)); }
        // Codes a lock closed (or that came back after it) wait on the account's page; each unlock says so until they're seen.
        foreach (var a in unseenCodes.Keys.Where(a => Account(a) != null && KnownAccount(a) != null))
            Warn(Lf("The new recovery codes for {name} haven't been saved yet. Open Settings → {username} to see them.", ("name", KnownAccount(a)!.Name), ("username", KnownAccount(a)!.Username)));
    }

    /// <summary>Auto-lock after the idle time, while unlocked or in the lock screen's sign-in.</summary>
    void WatchIdle()
    {
        idle?.Cancel();
        var cts = idle = new CancellationTokenSource();
        _ = Loop();
        async Task Loop()
        {
            while (!cts.IsCancellationRequested)
            {
                try { await Task.Delay(15_000, cts.Token); } catch (OperationCanceledException) { return; }
                var minutes = Store.AutoLockMinutes;
                if (minutes > 0 && DateTime.UtcNow - lastTouch > TimeSpan.FromMinutes(minutes)) Lock();
                else PollApprovals();
            }
        }
    }

    /// <summary>Any click or key press counts as activity for auto-lock.</summary>
    public void Touch() => lastTouch = DateTime.UtcNow;

    /// <summary>Set while a Windows Hello prompt or a file dialog is up, so "lock immediately" doesn't fire for it.</summary>
    public bool External { get; set; }

    /// <summary>The window is in front again: pick up what changed meanwhile (on the phone, say), at most every half minute.</summary>
    public void Foregrounded()
    {
        Approving = false;
        if (!Locked && DateTime.UtcNow - lastSync > TimeSpan.FromSeconds(30)) SyncAll();
        // Perhaps somewhere else by now. Not while Windows is asking the person, nor after a no.
        if (Fix is Fix.Found or Fix.Failed) LookNearby();
    }

    /// <summary>The window was minimized or lost the focus: lock now if set to.</summary>
    /// <remarks>
    /// Not while a sign-in waits for a security key and its approval page was opened in the browser (or, on the lock
    /// screen, at all): locking would drop that sign-in.
    /// </remarks>
    /// <remarks>
    /// A secret just copied stays until its time is up, though: switching to another app is how it gets pasted.
    /// </remarks>
    public void Backgrounded() { if (Store.AutoLockMinutes == 0 && !External && !(KeyPage != null && (Approving || Locked))) Lock(keepClipboard: true); }

    /// <summary>The person opened a security key's approval page in the browser; it lasts until the window is back in front.</summary>
    public bool Approving { get; set; }

    public void Lock() => Lock(keepClipboard: false);

    void Lock(bool keepClipboard)
    {
        if (KeyPage != null) CancelKeyStep();
        var owner = OwnerChecked;
        OwnerChecked = false;
        Toast = null;
        // Already locked by switching apps, which kept a copied secret and opened attachments: any other lock (Windows
        // locking) clears them now.
        if (!keepClipboard) { ClearClipboard(); WipeOpened(); }
        if (Locked && Accounts.Length == 0 && opening == 0 && !owner) return;
        epoch++;
        AbandonSetup();
        // Without a stored session the next unlock signs in again, so end these.
        Core.Lock(!SessionsStored);
        ClearScreen(keepClipboard);
    }

    /// <summary>What a lock leaves on screen: nothing open, nothing shown.</summary>
    void ClearScreen(bool keepClipboard = false)
    {
        idle?.Cancel();
        Accounts = []; Items = []; Vaults = []; Watch = []; Dismissed = []; Duplicates = []; Reused = []; SitesKnown = false;
        Breached = new Dictionary<string, ulong>();
        BreachChecked = false;
        breachSeen.Clear();
        BreachError = null;
        ForgetPosition();
        breachRun++; // a check still running stops, and the next unlock may start its own
        BreachChecking = false;
        // Opened attachments go with any lock but switching apps, which is how one gets opened (as a copied secret stays),
        // and then a little later.
        if (keepClipboard) _ = WipeLater(++wipeAt); else WipeOpened();
        inbox.Clear();
        approvals.Clear();
        Filter = new Filter.All();
        Query = "";
        Wipe(ref helloKey);
        if (!keepClipboard) ClearClipboard();
        Locked = true;
        Notify();
    }

    static void Wipe(ref byte[]? key)
    {
        if (key != null) CryptographicOperations.ZeroMemory(key);
        key = null;
    }

    /// <summary>
    /// Sign out of one account. A locked one's Windows Hello session opens first (one prompt), so it ends on the server too.
    /// <paramref name="deleted"/>: the server deleted the account, with its sessions, and Rust forgot it already, so only
    /// this PC's records of it go.
    /// </summary>
    public async Task SignOut(string id, bool deleted = false)
    {
        if (KnownAccount(id) is not { } account) return;
        var server = account.Server;
        UnlockData? stored = null;
        try
        {
            if (!deleted && Account(id) == null && Store.HasSession(id) && HelloAvailable)
            {
                var key = helloKey;
                try
                {
                    key ??= await hello.Key(create: false);
                    if (key != null) stored = Store.Session(id, key);
                }
                // A cancel, a reset or broken Windows Hello, a damaged session: signed out here all the same, as Android's "Skip".
                catch (Exception) { }
                finally { if (!ReferenceEquals(key, helloKey)) Wipe(ref key); }
                if (KnownAccount(id) == null) return; // signed out meanwhile
            }
            var replaced = Store.SessionIds(id).ToList();
            if (Store.HelloSessionId(id) is string h) replaced.Add(h);
            // Forgotten here first: the server may take a while, and the app may be closed meanwhile. A failed write still
            // ends the sessions, which a retry couldn't: the store has already dropped their ids in memory.
            var saved = Saved(() => Store.Forget(id));
            WipeOpened(id);
            if (heldWarning?.Account == id) heldWarning = null;
            unseenCodes.Remove(id);
            Known = (KnownAccount[])[.. Known.Where(k => k.Id != id)];
            inbox.Remove(id);
            approvals.Remove(id);
            saved &= Saved(() => Store.Known = Known);
            if (!saved) Warn(Lf("This PC couldn't save that it signed out of {name}, so it may show the account again after a restart. If it does, free some disk space and sign out of it again.", ("name", account.Name)));
            if (Known.Count == 0)
            {
                Toast = null;
                epoch++;
                ClearScreen();
            }
            // Only its token: the Account Key stays here, where it's zeroed.
            if (!deleted) await Call(c => c.SignOut(id, server, stored == null ? null : stored with { AccountId = [], AccountKey = [] }, [.. replaced]));
        }
        finally { if (stored != null) CryptographicOperations.ZeroMemory(stored.AccountKey); }
        if (Locked) { Notify(); return; }
        Reload();
        if (Known.Count > 0 && Accounts.Length == 0) Lock();
    }

    public static string LostKey => L("This PC lost its copy of the Secret Key. Sign in again with your Emergency Kit.");

    /// <summary>
    /// Delete the account on its server for good (DESIGN "Deleting an account"), with the password, then forget it here
    /// as signing out does. A refusal (the only owner of a vault others use, say) throws with the server's reason.
    /// </summary>
    public async Task DeleteAccount(string id, string password)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        await Call(c => c.DeleteAccount(id, sk, password));
        await SignOut(id, deleted: true);
    }

    /// <summary>
    /// Add a device: sign in the device whose code was scanned (<see cref="PlaintextApp.PairingRequest"/>), sending it the
    /// username and Secret Key, once Windows Hello confirms it's the PC's owner where it's set up. False when it didn't.
    /// </summary>
    public async Task<bool> AnswerPairing(string id, PairingAsk ask)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        if (HelloAvailable && !await hello.Confirm(Lf("Confirm it's you to sign in {device}", ("device", ask.Device())))) return false;
        await Call(c => c.AnswerPairing(ask, sk));
        return true;
    }

    /// <summary>
    /// Add a security key that signing in on a new device will need (DESIGN "Signing in with a security key"): the key
    /// makes a credential for the server's address and proves it, and the password signs the change. The recovery codes
    /// when it's the account's first key, else none.
    /// </summary>
    public async Task<string[]> AddSigninKey(string id, string password, string name, ISecurityKey key, IReadOnlyList<byte[]> have)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        var r = await Call(c => c.SigninKeyRequest(id));
        var registration = await key.Register(r, have);
        // Asked at once: the server takes the proof for two minutes.
        var proof = await Call(c => c.SigninKeyProof(id, registration));
        var (authData, signature) = await key.Prove(r.RpId, proof);
        var codes = await Call(c => c.AddSigninKey(id, sk, password, name.Trim(), proof, new SigninKeyAnswer(authData, signature)));
        if (codes.Length > 0) unseenCodes[id] = codes;
        return codes;
    }

    /// <summary>
    /// Recovery codes the server gave with an account's first key or made new, until the person says they saved them: they're never
    /// shown again, so a lock that closes them keeps them for after the unlock (with a word on the banner then). Removing
    /// the last key makes them useless, so they go then.
    /// </summary>
    readonly Dictionary<string, string[]> unseenCodes = [];
    public string[]? UnseenCodes(string id) => unseenCodes.GetValueOrDefault(id);
    public void CodesSeen(string id) => unseenCodes.Remove(id);

    /// <summary>Stop a security key being needed to sign in; with the <paramref name="last"/> one gone, none is, and the recovery codes stop working.</summary>
    public async Task RemoveSigninKey(string id, string password, byte[] key, bool last)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        await Call(c => c.RemoveSigninKey(id, sk, password, key));
        if (last) unseenCodes.Remove(id);
    }

    /// <summary>
    /// New recovery codes in place of the account's current ones, kept until they're seen as the first key's are. A
    /// dropped connection may come after the server made them, so it says the old ones may be gone.
    /// </summary>
    public async Task<string[]> NewRecoveryCodes(string id, string password)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        var e = epoch;
        string[] codes;
        try { codes = await Call(c => c.NewRecoveryCodes(id, sk, password)); }
        catch (PlaintextException.Network x)
        {
            // A lock meanwhile closed the dialog this would show in.
            if (epoch != e) Warn(L("Plaintext locked before it could show your new recovery codes, so the old ones may no longer work. Make new ones again under Settings → your account."));
            throw new UserError(Lookup(x.Message) + " " + L("Your old recovery codes may no longer work, so make new ones again."));
        }
        unseenCodes[id] = codes;
        return codes;
    }

    /// <summary>
    /// Refuse (<paramref name="on"/>) or allow sign-ins approved on the server's page. On, this PC then signs in to the
    /// account only with the key itself or a recovery code, and the server signs out the sessions the key didn't let in.
    /// </summary>
    public async Task SetSigninDirectOnly(string id, string password, bool on)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        await Call(c => c.SetSigninDirectOnly(id, sk, password, on));
        // The server ended the sessions the key didn't let in, which can be this PC's Windows Hello one (a session it kept
        // stays sealed: resealing would ask Windows Hello for nothing).
        if (!on || !Store.Hello || !HelloAvailable || Store.HelloSessionId(id) is not { } held) return;
        try { if ((await Call(c => c.Sessions(id))).Any(x => x.Id == held)) return; }
        catch (Exception) { return; } // the next Windows Hello unlock finds out
        await Reseal(id);
    }

    /// <summary>
    /// Change an open account's password. The server ends every other session, so when Windows Hello keeps another one
    /// (this one was opened with the password), this one is sealed in its place, or Windows Hello wouldn't open it again.
    /// </summary>
    public async Task ChangePassword(string id, string old, string password)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        await Call(c => c.ChangePassword(id, sk, old, password));
        await Reseal(id);
    }

    /// <summary>
    /// After the server ended this PC's other sessions, Windows Hello's is this one again. Best effort: where it isn't,
    /// the session the server ended is forgotten, so the next unlock asks for the password and seals again.
    /// </summary>
    async Task Reseal(string id)
    {
        if (!Store.Hello || !HelloAvailable || Store.HelloSessionId(id) is not { } held) return;
        var e = epoch;
        try
        {
            var u = await Call(c => c.UnlockData(id));
            try
            {
                if (Ffi.SessionId(u.Token) == held) return;
                if (!await Seal(id, u, create: false)) Saved(() => Store.ForgetSession(id));
            }
            finally { CryptographicOperations.ZeroMemory(u.AccountKey); }
        }
        catch (Exception) { Saved(() => Store.ForgetSession(id)); }
        // Locked while Windows Hello asked: the lock wiped its key, so it doesn't stay in memory now.
        if (epoch != e) Wipe(ref helloKey);
    }

    /// <summary>
    /// Settings → Add a device: the sign-in code another device scans (server, username and Secret Key), once Windows
    /// Hello confirms it's the PC's owner where it's set up. Null when it didn't.
    /// </summary>
    public async Task<string?> DeviceCode(string id)
    {
        var sk = Store.SecretKey(id) ?? throw new UserError(LostKey);
        if (HelloAvailable && !await hello.Confirm(L("Confirm it's you to show the sign-in code"))) return null;
        return Core.AddDeviceCode(id, sk);
    }

    /// <summary>
    /// Settings → Emergency Kit's Save as PDF, Print and Copy as text: the kit holds the Secret Key, so Windows Hello
    /// confirms it's the PC's owner first where it's set up, as for the sign-in code. False when it didn't.
    /// </summary>
    public async Task<bool> ConfirmKit() => !HelloAvailable || await hello.Confirm(L("Confirm it's you to get your Emergency Kit"));

    // ----- Data -----

    public void SetFilter(Filter f) { Filter = f; Reload(); if (f is Filter.Nearby) LookNearby(); }
    public void SetQuery(string q) { Query = q; Requery(); }

    /// <summary>The sidebar's kinds of item (in the order New item lists them) and tags (A to Z), each with how many items outside Archive have it.</summary>
    public (string Kind, int Count, string Icon)[] Kinds { get; private set; } = [];
    public (string Tag, int Count)[] Tags { get; private set; } = [];
    /// <summary>How many items there are outside Archive and Recently Deleted (Getting started's import step goes at 20).</summary>
    public int Total { get; private set; }

    /// <summary>An item outside Archive has a location Nearby could find it by: without one, the sidebar doesn't offer Nearby.</summary>
    public bool HasPlaces { get; private set; }
    /// <summary>Asks Windows where this PC is, on the caller's thread (the app sets it; the tests say).</summary>
    public Func<Task<(Fix, Position?)>> Locate { get; set; } = () => Task.FromResult<(Fix, Position?)>((Fix.Failed, null));
    /// <summary>Nearby's position and how asking for it stands, only while its list is the one shown.</summary>
    public Fix Fix { get; private set; }
    public Position? Here { get; private set; }
    /// <summary>How far away Nearby's items are, in meters, by <see cref="ItemRef.Key"/>.</summary>
    public IReadOnlyDictionary<string, double> Meters { get; private set; } = new Dictionary<string, double>();
    int look;

    /// <summary>Find where this PC is, once, for Nearby. What was near last time stays until there's an answer.</summary>
    public async void LookNearby()
    {
        if (Locked || listHidden || Filter is not Filter.Nearby) return;
        var mine = ++look;
        Fix = Fix.Looking;
        Notify();
        var (fix, at) = await Locate();
        if (mine != look) return; // another look, another list or a lock since
        (Fix, Here) = (fix, at);
        Requery();
    }

    /// <summary>Whether the window shows the list, or a page in its place: Nearby neither looks nor holds a position then.</summary>
    public void ShowList(bool shown)
    {
        if (listHidden != shown) return;
        listHidden = !shown;
        if (Filter is not Filter.Nearby) return;
        if (shown) { LookNearby(); return; }
        ForgetPosition();
        Requery();
    }
    bool listHidden;

    /// <summary>Nearby's list closed: where this PC was goes with it.</summary>
    void ForgetPosition()
    {
        look++;
        (Fix, Here, Meters) = (Fix.Looking, null, new Dictionary<string, double>());
    }

    /// <summary>Re-read lists from Rust's in-memory copies: cheap, no network.</summary>
    public void Reload()
    {
        Accounts = Core.Accounts();
        Vaults = Core.Vaults();
        var found = Core.Watchtower();
        (Watch, Dismissed, Duplicates, Reused, SitesKnown) = (found.Items, found.Dismissed, found.Duplicates, found.Reused, found.SitesKnown);
        // One pass over every item: the sidebar's kinds and tags.
        var every = Core.Items(null, null, "", false);
        (Kinds, Tags) = KindsAndTags(every, KindOrder);
        Total = every.Length;
        HasPlaces = every.Any(i => i.Placed);
        // The last item of a kind or with a tag gone, a vault left or its account signed out of: back to every item.
        if ((Filter is Filter.Vault fv && Vault(fv.Account, fv.Id) == null) || (Filter is Filter.Kind fk && !Kinds.Any(k => k.Kind == fk.Id)) || (Filter is Filter.Tag ft && !Tags.Any(t => t.Tag == ft.Name)) || (Filter is Filter.Nearby && !HasPlaces)) Filter = new Filter.All();
        // Not in Requery: a search key changes no item, so the open one isn't drawn again.
        Version++;
        Requery();
    }

    static readonly List<string> KindOrder = [.. Ffi.ItemKinds().Select(k => k.Id)];

    /// <summary>Kinds in <paramref name="order"/> (one it doesn't know last) and tags A to Z, with how many of <paramref name="items"/> have each, and the picture of someone's own kind.</summary>
    public static ((string, int, string)[] Kinds, (string, int)[] Tags) KindsAndTags(IEnumerable<ItemSummary> items, IList<string> order)
    {
        var kinds = new Dictionary<string, int>();
        var icons = new Dictionary<string, string>();
        var tags = new Dictionary<string, int>();
        foreach (var i in items)
        {
            kinds[i.Kind] = kinds.GetValueOrDefault(i.Kind) + 1;
            if (i.Icon.Length > 0 && !order.Contains(i.Kind)) icons.TryAdd(i.Kind, i.Icon);
            foreach (var t in i.Tags) tags[t] = tags.GetValueOrDefault(t) + 1;
        }
        int At(string k) => order.IndexOf(k) is var n and >= 0 ? n : int.MaxValue;
        return ([.. kinds.OrderBy(k => At(k.Key)).Select(k => (k.Key, k.Value, icons.GetValueOrDefault(k.Key, "")))],
            [.. tags.OrderBy(t => t.Key.ToLowerInvariant(), StringComparer.Ordinal).ThenBy(t => t.Key, StringComparer.Ordinal).Select(t => (t.Key, t.Value))]);
    }

    /// <summary>
    /// Rename a tag (or take it off, <paramref name="to"/> null) on every item that has it, in every account and vault
    /// you can edit: the sidebar's tag menu (UI.md "Desktop sidebar"). A list showing the tag follows it to its new name.
    /// </summary>
    public void Retag(string from, string? to) => Act("retag", async () =>
    {
        var e = epoch;
        to = to?.Trim();
        Retagged r;
        try { r = await Call(c => c.Retag(from, to)); }
        catch (Exception) { if (epoch == e && !Locked) Reload(); throw; } // what changed before the failure shows
        if (epoch != e) return;
        // Before the reload, which would go back to every item with the old name gone. Not a list picked meanwhile.
        if (to != null && Filter is Filter.Tag t && t.Name == from) Filter = new Filter.Tag(to);
        Reload();
        if (r.Items > 0) Flash(to != null ? Lf("Renamed the tag on {n} items", ("n", r.Items)) : Lf("Took the tag off {n} items", ("n", r.Items)));
        // One banner for both, so neither hides the other.
        static string Names(string[] l) => string.Join(", ", l.Select(Text.VaultName));
        var said = new List<string>();
        if (r.Failed.Length > 0) said.Add(Lf("The tag changed on this device, but {vaults} didn't take it yet. The next sync tries again.", ("vaults", Names(r.Failed))));
        if (r.Skipped.Length > 0) said.Add(Lf("You can only view {vaults}, so the items there keep the tag.", ("vaults", Names(r.Skipped))));
        if (said.Count > 0) Say(string.Join(" ", said));
    });

    /// <summary>The list's width beside the item (px), in panes <paramref name="total"/> wide: as last dragged, else a quarter of them between <paramref name="min"/> and <paramref name="dflt"/>; never under <paramref name="min"/>, nor so wide the item gets under <see cref="ItemMin"/>.</summary>
    public static double ListWidth(double saved, double total, double min, double dflt)
    {
        var want = saved > 0 ? saved : Math.Clamp(total * 0.25, min, dflt);
        return Math.Max(Math.Min(want, total - ItemMin), min);
    }

    /// <summary>The narrowest the item beside the list gets while the list is dragged wider (UI.md "List width").</summary>
    public const double ItemMin = 360;

    /// <summary>
    /// The row to select as the list is drawn (<paramref name="rows"/> in list order, null for headings), UI.md "Desktop
    /// selection": the item selected before, else (only while the item shows beside the list) the last one opened, else
    /// the first. As the search changes (<paramref name="top"/>), the top match.
    /// </summary>
    public static int? Pick(IReadOnlyList<ItemRef?> rows, ItemRef? current, string last, bool top, bool beside)
    {
        int? At(Func<ItemRef, bool> want) { for (var i = 0; i < rows.Count; i++) if (rows[i] is { } r && want(r)) return i; return null; }
        if (!top && current != null && At(r => r == current) is { } c) return c;
        if (!beside) return null;
        return (top ? null : At(r => r.Key == last)) ?? At(_ => true);
    }

    /// <summary>
    /// Getting started's step to show (UI.md "Home"): importing until an import, its ✕ or 20 items (not where the empty
    /// state offers Import already, <paramref name="offerImport"/> false), then connecting a browser until one pairs or its ✕.
    /// </summary>
    public static (bool Import, bool Browser) SetupSteps(Store store, int total, bool browserPaired, bool offerImport)
    {
        var import = offerImport && !store.Imported && total < 20;
        return (import, !import && !store.BrowserDismissed && !browserPaired);
    }

    /// <summary>
    /// Re-read the list alone, for the search typed: a search key changes nothing else <see cref="Reload"/> reads (Linux
    /// measured 15 to 25 ms a key with 1,400 items reading it all).
    /// </summary>
    public void Requery()
    {
        ItemSummary[] All(bool archived) => Core.Items(null, null, Query, archived);
        if (Filter is not Filter.Nearby) ForgetPosition();
        var near = Here is { } h ? Core.Nearby(h.Lat, h.Lon, h.Accuracy, Query) : [];
        Meters = near.ToDictionary(n => new ItemRef(n.Item.AccountId, n.Item.VaultId, n.Item.Id).Key, n => n.Meters);
        IEnumerable<ItemSummary> list = Filter switch
        {
            Filter.Vault v => Core.Items(v.Account, v.Id, Query, false),
            Filter.Archive => All(true),
            Filter.Trash => Core.TrashedItems(Query),
            Filter.Favorites => All(false).Where(i => i.Favorite),
            Filter.Nearby => near.Select(n => n.Item),
            Filter.Kind k => All(false).Where(i => i.Kind == k.Id),
            Filter.Tag t => All(false).Where(i => i.Tags.Contains(t.Name)),
            _ => All(false),
        };
        if (Store.SortRecent && Filter is not (Filter.Trash or Filter.Nearby)) list = list.OrderByDescending(i => i.Updated);
        Items = [.. list];
        Notify();
    }

    bool syncAgain;
    bool syncAsked;
    DateTime lastSync;

    /// <summary>
    /// The sync an unlock started is done: a Windows Hello unlock opens from this PC's copies, so what reads credentials
    /// right after it (a passkey, a browser's fill) waits for what the server has, and for an account it signed out.
    /// </summary>
    public async Task Synced(CancellationToken ct = default)
    {
        while (Syncing) await Task.Delay(100, ct);
    }

    public async void SyncAll(bool asked = false)
    {
        if (Locked) return;
        if (asked) syncAsked = true;
        if (Syncing) { syncAgain = true; return; }
        Syncing = true;
        lastSync = DateTime.UtcNow;
        syncAgain = false;
        // Only a sync that began before a drop can bring its entry back; one that begins now asks the server afresh.
        droppedInbox.Clear();
        Notify();
        var e = epoch;
        var results = await Task.WhenAll(Accounts.Select(a => a.Id).Select(id => Task.Run(() =>
        {
            try
            {
                Core.Sync(id);
                InboxEntry[]? box = null;
                AgentApproval[]? asks = null;
                try { box = Core.Inbox(id); asks = Core.Approvals(id); } catch (Exception) { } // the Inbox keeps what it had
                return (id, (Exception?)null, box, asks);
            }
            catch (Exception x)
            {
                return (id, x, (InboxEntry[]?)null, (AgentApproval[]?)null);
            }
        })));
        Exception? first = null;
        var wasAsked = syncAsked;
        syncAsked = false;
        if (epoch == e) approvalsRead = DateTime.UtcNow;
        foreach (var (id, err, box, asks) in results)
        {
            if (box != null && epoch == e && Known.Any(k => k.Id == id)) inbox[id] = [.. box.Where(x => !droppedInbox.Contains(x.Id))];
            if (asks != null && epoch == e && Known.Any(k => k.Id == id)) SetApprovals(id, [.. asks.Where(x => !droppedInbox.Contains(x.Id))]);
            switch (err)
            {
                case null or PlaintextException.Locked: break;
                case PlaintextException.Network: if (wasAsked) first ??= err; break;
                case PlaintextException.SignedOut:
                    // The server ended this session: drop it here too (the password signs in again). Not after a lock
                    // meanwhile: an unlock since may have opened the account again (its own sync finds this), or a
                    // password unlock stored a new session.
                    if (epoch == e)
                    {
                        Core.Forget(id);
                        Saved(() => Store.ForgetSession(id));
                    }
                    inbox.Remove(id);
                    approvals.Remove(id);
                    // Named: a Windows Hello unlock opens every account before this sync finds which one was signed out.
                    first ??= KnownAccount(id) is { } k ? new UserError(Lf("{name} was signed out. Enter its password to sign in again.", ("name", k.Name))) : err;
                    break;
                default: first ??= err; break;
            }
        }
        Syncing = false;
        var lockedMeanwhile = epoch != e;
        if (!Locked) Reload();
        if (Accounts.Length == 0 && !Locked) Lock();
        if (first != null) { if (!lockedMeanwhile) Show(first); }
        else ShowProblems();
        Notify();
        if (syncAgain) SyncAll();
    }

    /// <summary>Server notices shown in this run, as "account/notice": one the server didn't hear dismissed (offline, say) doesn't come back until the next launch.</summary>
    readonly HashSet<string> noticesShown = [];

    /// <summary>The first account's server notice (a change to its terms, say) not shown in this run, for the window to show once.</summary>
    public (AccountInfo Account, NoticeInfo Notice)? TakeNotice()
    {
        if (Locked || Onboarding) return null;
        foreach (var a in Accounts)
            if (a.Notice is { } n && noticesShown.Add($"{a.Id}/{n.Id}")) return (a, n);
        return null;
    }

    /// <summary>The window couldn't show it after all (another dialog was open): it's offered again.</summary>
    public void NoticeNotShown(string account, string id) => noticesShown.Remove($"{account}/{id}");

    /// <summary>The person has read the server's notice: no device shows it again.</summary>
    public async Task DismissNotice(string account, string id)
    {
        try { await Call(c => { c.DismissNotice(account, id); return true; }); }
        catch (Exception e) { Show(e); }
    }

    /// <summary>What the sync couldn't do (vaults that didn't verify, a damaged copy, a vault to leave), one at a time.</summary>
    void ShowProblems()
    {
        var all = Accounts.SelectMany(a => a.Problems).ToList();
        if (all.Count == 0 || WarningUp) return;
        Banner = Text.Problem(all[problemTurn++ % all.Count]);
    }

    public VaultInfo? Vault(string account, string id) => Vaults.FirstOrDefault(v => v.AccountId == account && v.Id == id);
    public bool CanWrite(string account, string vault) => Vault(account, vault)?.Role is Role r && r != Role.Reader;

    /// <summary>Where a new item goes: the selected vault if writable, else the default vault of its (or the first) account.</summary>
    public (string Account, string Vault)? NewItemTarget()
    {
        if (Filter is Filter.Vault f && CanWrite(f.Account, f.Id)) return (f.Account, f.Id);
        var acct = (Filter as Filter.Vault)?.Account ?? Accounts.FirstOrDefault()?.Id;
        if (acct == null) return null;
        var d = Vaults.FirstOrDefault(v => v.AccountId == acct && v.IsDefault);
        return d == null ? null : (acct, d.Id);
    }

    public ItemData? Item(ItemRef r)
    {
        try { return Core.Item(r.Account, r.Vault, r.Item); }
        catch (PlaintextException) { return null; }
    }

    public ItemSummary? Summary(ItemRef r) =>
        Core.Items(r.Account, r.Vault, "", false).Concat(Core.Items(r.Account, r.Vault, "", true)).Concat(Core.TrashedItems(""))
            .FirstOrDefault(s => s.AccountId == r.Account && s.VaultId == r.Vault && s.Id == r.Item);

    /// <summary>Saves not kept on this PC yet: quitting waits for them, and stays if one is refused (<see cref="SavesRefused"/>).</summary>
    public int Saving { get; private set; }
    public int SavesRefused { get; private set; }

    /// <summary>The last Save's push (<see cref="Save"/>), for the tests to wait on.</summary>
    public Task Pushing { get; private set; } = Task.CompletedTask;

    /// <summary>
    /// Save an edited item, or add a new one under <paramref name="newId"/> (made when its editor opened), on this PC only
    /// (no request: milliseconds), so the editor closes at once and the list shows it; the server gets it in the
    /// background (<see cref="Pushing"/>), which never holds the window or the next action up. Over a slow link the old
    /// Save waited a pull and a push (DESIGN "Saving an item"). Throws only when this PC refuses it itself (a vault it
    /// knows is read-only, say), with nothing saved.
    /// </summary>
    public async Task Save(string account, string vault, string? id, string newId, ItemData data)
    {
        var before = id == null ? "" : Item(new ItemRef(account, vault, id))?.Password ?? "";
        var e = epoch;
        Saving++;
        try { await Call(c => c.SaveHere(account, vault, id ?? newId, id == null, data)); }
        catch { if (epoch == e) SavesRefused++; throw; }
        finally { Saving--; }
        if (epoch != e) return;
        Reload();
        Pushing = Push(account, vault);
        // Watchtower's breach count for that password is out of date: check again (the other passwords' counts are kept).
        if (data.Password != before && Store.BreachCheck)
        {
            // Gone at once, so a check that fails (or failed already) doesn't leave the old count on it.
            Breached = Breached.Where(b => b.Key != new ItemRef(account, vault, id ?? newId).Key).ToDictionary();
            if (!BreachChecked && !BreachChecking && BreachError == null) return; // not checked yet: Watchtower will
            breachRun++;
            BreachChecking = false;
            CheckBreaches();
        }
    }

    /// <summary>Every vault's own item templates by name, one in a vault two accounts here share only once.</summary>
    public OwnTemplate[] Templates =>
        [.. Vaults.SelectMany(v => v.Templates.Select(t => new OwnTemplate(v, t)))
            .GroupBy(o => (o.Vault.Id, o.Template.Id)).Select(g => g.FirstOrDefault(o => o.CanEdit) ?? g.First())
            .OrderBy(o => o.Template.Name.ToLowerInvariant(), StringComparer.Ordinal).ThenBy(o => o.Template.Id, StringComparer.Ordinal)];

    /// <summary>Save a template in a vault, or delete it (<paramref name="template"/> null), on this PC first, then send it as <see cref="Save"/> does.</summary>
    public async Task KeepTemplate(string account, string vault, string id, TemplateData? template)
    {
        var e = epoch;
        await Call(c => { if (template == null) c.DeleteTemplate(account, vault, id); else c.SaveTemplate(account, vault, template); });
        if (epoch != e) return;
        Reload();
        Pushing = Push(account, vault);
    }

    /// <summary>Sends what <see cref="Save"/> kept here. Offline it waits for the next sync; the server refusing it (out of storage, a vault now read-only) is said on the banner, and the change stays here as an offline one does.</summary>
    async Task Push(string account, string vault)
    {
        var e = epoch;
        try { await Call(c => c.PushVault(account, vault)); }
        catch (Exception x) { if (epoch == e) Show(x); return; }
        if (epoch == e) Reload();
    }

    public void SetFlags(ItemRef r, bool favorite, bool archived) => Act("flags/" + r.Key, async () =>
    {
        await Call(c => c.SetFlags(r.Account, r.Vault, r.Item, favorite, archived));
        Reload();
    });

    /// <summary>Deleting moves the item to Recently Deleted, with Undo on the toast instead of asking first.</summary>
    public void Delete(ItemRef r, string title, Action? closed = null) => Act("delete/" + r.Key, async () =>
    {
        var e = epoch;
        await Call(c => c.TrashItem(r.Account, r.Vault, r.Item));
        if (epoch != e) return;
        closed?.Invoke();
        Reload();
        Flash(Lf("Moved {title} to Recently Deleted", ("title", Text.Untitled(title))), () => Restore(r));
    });

    static ItemKey[] Keys(IEnumerable<ItemRef> refs) => [.. refs.Select(r => new ItemKey(r.Account, r.Vault, r.Item))];

    /// <summary>The items a batch (<see cref="MoveMany"/>, <see cref="DeleteMany"/>) is working on, by <see cref="ItemRef.Key"/>.</summary>
    public readonly HashSet<string> InBatch = [];

    /// <summary>
    /// Delete several items at once (the list's selection), with one Undo for all of them: one pull and one push per vault,
    /// however many (UI.md "Selecting many"). <paramref name="done"/> runs once they're gone, before the list is read again.
    /// </summary>
    public void DeleteMany(IReadOnlyList<ItemRef> refs, Action? done = null) => Act("items-delete", async () =>
    {
        var e = epoch;
        InBatch.UnionWith(refs.Select(r => r.Key));
        BatchResult[] results;
        try { results = await Call(c => c.TrashBatch(Keys(refs), true)); }
        finally { InBatch.ExceptWith(refs.Select(r => r.Key)); }
        if (epoch != e) return;
        done?.Invoke();
        Reload();
        var gone = refs.Where((_, i) => results[i].Error == null).ToArray();
        if (results.FirstOrDefault(r => r.Error != null) is { } bad)
            Say(Lf("{n} items couldn't be deleted: {error}", ("n", refs.Count - gone.Length), ("error", Lookup(bad.Error!))));
        if (gone.Length > 0)
            Flash(Lf("Moved {n} items to Recently Deleted", ("n", gone.Length)), () => Act("items-restore", async () =>
            {
                // All in one go; the first failure goes on the banner.
                var back = await Call(c => c.TrashBatch(Keys(gone), false));
                Reload();
                if (back.FirstOrDefault(r => r.Error != null) is { } x) Say(Lookup(x.Error!));
            }));
    });

    public const string MovingMany = "items-move";

    /// <summary>
    /// Move several items (the list's selection) to <paramref name="to"/> at once, in a few requests however many, with
    /// <paramref name="progress"/> told each step and how many items move (UI.md "Selecting many"). Ones already there are
    /// skipped, ones in a vault you can only view fail, and the ones that fail are listed while the rest stay moved. Null
    /// when another batch still runs (a toast says so) or a lock cut it short (said after the unlock).
    /// </summary>
    public async Task<MoveOutcome?> MoveMany(IReadOnlyList<ItemRef> refs, VaultInfo to, Action<MoveStep, int> progress)
    {
        if (!Running.Add(MovingMany)) { Flash(L("Still moving the last items")); return null; }
        Notify();
        try
        {
            var e = epoch;
            var titles = Items.ToDictionary(i => new ItemRef(i.AccountId, i.VaultId, i.Id).Key, i => Text.Untitled(i.Title));
            string Title(ItemRef r) => titles.GetValueOrDefault(r.Key) ?? Text.Untitled("");
            var name = Text.VaultName((Vault(to.AccountId, to.Id) ?? to).Name);
            var (skipped, failed, work) = (0, new List<string>(), new List<ItemRef>());
            foreach (var r in refs)
            {
                // The vault itself, through whichever of your accounts it's shared with.
                if (r.Vault == to.Id) skipped++;
                else if (!CanWrite(r.Account, r.Vault)) failed.Add(Lf("{title}: you can only view its vault.", ("title", Title(r))));
                else work.Add(r);
            }
            progress(new MoveStep.Checking(), work.Count);
            BatchResult[] results = [];
            InBatch.UnionWith(work.Select(r => r.Key));
            try { if (work.Count > 0) results = await Call(c => c.MoveBatch(Keys(work), to.AccountId, to.Id, new MoveSteps(s => progress(s, work.Count)))); }
            finally { InBatch.ExceptWith(work.Select(r => r.Key)); }
            var (moved, cut) = (0, 0);
            foreach (var (r, res) in work.Zip(results))
            {
                if (res.Error == null) { moved++; continue; }
                if (res.Locked) cut++;
                failed.Add(Lf("{title}: {error}", ("title", Title(r)), ("error", Lookup(res.Error))));
            }
            // Locked meanwhile: said after the unlock. The ones it had already copied finish moving with the unlock's sync.
            if (epoch != e)
            {
                var said = Lf("Plaintext locked while moving {n} items to {name}, with {moved} moved. Any it had already copied there finish moving now; the rest stayed where they were.",
                    ("n", refs.Count), ("name", name), ("moved", moved));
                // Held for when its account unlocks, unless that's now; nothing for an account signed out.
                if ((moved > 0 || cut > 0) && KnownAccount(to.AccountId) != null)
                {
                    if (Locked || Account(to.AccountId) == null) heldWarning = (to.AccountId, said);
                    else { Reload(); Warn(said); }
                }
                return null;
            }
            Reload();
            return new MoveOutcome(name, moved, skipped, [.. failed]);
        }
        finally { Running.Remove(MovingMany); Notify(); }
    }

    /// <summary>The core's move steps, handed on (on the move's thread).</summary>
    sealed class MoveSteps(Action<MoveStep> step) : MoveListener
    {
        public void Step(MoveStep s) { try { step(s); } catch (Exception) { } }
    }

    public void Restore(ItemRef r) => Act("restore/" + r.Key, async () =>
    {
        await Call(c => c.RestoreItem(r.Account, r.Vault, r.Item));
        Reload();
    });

    public void DeleteForGood(ItemRef r) => Act("purge/" + r.Key, async () =>
    {
        await Call(c => c.PurgeItem(r.Account, r.Vault, r.Item));
        Reload();
    });

    /// <summary>Bring back the version saved at <paramref name="at"/>, found by its date where it runs: a sync meanwhile may have moved it.</summary>
    public void RestoreVersion(ItemRef r, ulong at, Action? done = null) => Act("version/" + r.Key, async () =>
    {
        var e = epoch;
        await Call(c =>
        {
            try { c.RestoreVersionAt(r.Account, r.Vault, r.Item, at); }
            catch (PlaintextException.NotFound) { throw new UserError(L("This version can't be read.")); } // dropped by the cap meanwhile
        });
        if (epoch != e) return;
        Reload();
        done?.Invoke();
        Flash(L("Version restored"));
    });

    /// <summary>Delete a passkey from the item, on every device. Passkeys aren't versioned, so it's gone for good.</summary>
    public void RemovePasskey(ItemRef r, byte[] credentialId) => Act("passkey/" + r.Key, async () =>
    {
        var e = epoch;
        await Call(c => c.RemovePasskey(r.Account, r.Vault, r.Item, credentialId));
        if (epoch != e) return;
        Reload();
        Flash(L("Passkey deleted"));
    });

    /// <summary>Dismiss a Watchtower finding on an item (<paramref name="ids"/>: a group of copies in its vault), on every device, with Undo on the toast; or show it again.</summary>
    public void Dismiss(Finding finding, ItemRef r, string title, bool dismissed, string[]? ids = null) => Act("dismiss/" + r.Key, async () =>
    {
        var e = epoch;
        await Call(c => c.SetDismissed(r.Account, r.Vault, ids ?? [r.Item], finding, dismissed));
        if (epoch != e) return;
        Reload();
        var name = ("title", (object)Text.Untitled(title));
        if (dismissed) Flash(finding == Finding.NoTwoFactor ? Lf("Stopped suggesting two-factor for {title}", name) : Lf("Dismissed for {title}", name), () => Dismiss(finding, r, title, false, ids));
    });

    public const string Merging = "items-merge";

    /// <summary>What merging <paramref name="refs"/> (a group of copies, or the selection) would do, to ask which one to keep; null when there aren't two of them here any more.</summary>
    public MergePreview? MergePreview(IEnumerable<ItemRef> refs) => Core.MergePreview(Keys(refs)) is { Rows.Length: > 1 } p ? p : null;

    /// <summary>Why the selection can't be merged into one item, if it can't.</summary>
    public string? MergeOff(IReadOnlyList<ItemRef> refs)
    {
        if (refs.FirstOrDefault(r => !CanWrite(r.Account, r.Vault)) is { } off)
            return Lf("You can only view {vault}, so its items can’t be merged.", ("vault", Text.VaultName(Vault(off.Account, off.Vault)?.Name ?? "")));
        var set = refs.ToHashSet();
        var kinds = Items.Where(i => set.Contains(new ItemRef(i.AccountId, i.VaultId, i.Id))).Select(i => i.Kind).Distinct().Count();
        return kinds > 1 ? L("Only items of the same type can be merged.") : null;
    }

    /// <summary>Make one item of several: <paramref name="keep"/> gets everything the others have that it doesn't, and they go to Recently Deleted. <paramref name="after"/> hears the one kept before the list is read again.</summary>
    public void Merge(IReadOnlyList<ItemSummary> others, ItemSummary keep, Action<ItemRef>? after = null) => Act(Merging, async () =>
    {
        var e = epoch;
        ItemKey Key(ItemSummary i) => new(i.AccountId, i.VaultId, i.Id);
        var results = await Call(c => c.MergeBatch(Key(keep), [.. others.Select(Key)]));
        if (epoch != e) return;
        after?.Invoke(new ItemRef(keep.AccountId, keep.VaultId, keep.Id));
        Reload();
        var title = ("title", (object)Text.Untitled(keep.Title));
        var stayed = others.Zip(results).Where(x => x.Second.Error != null).Select(x => Lf("{title}: {error}", ("title", Text.Untitled(x.First.Title)), ("error", Lookup(x.Second.Error!)))).ToArray();
        if (stayed.Length == 0) Flash(Lf("Merged into {title}", title));
        else Say(Lf("Merged into {title}, but {n} items stayed where they were: {failures}", title, ("n", stayed.Length), ("failures", string.Join("; ", stayed))));
    });

    // ----- Item links and related items (DESIGN "Related items and item links") -----

    /// <summary>
    /// An item link opened from anywhere, until the window can show its item (<see cref="TakeLink"/>): after the unlock when
    /// locked. Or a one-time code's, <c>otpauth://totp/…</c> (<see cref="TakeCode"/>), which holds a secret: never logged.
    /// </summary>
    public string? Link { get; private set; }
    /// <summary>A sync was asked for <see cref="Link"/>'s item, which this PC didn't have.</summary>
    bool linkSynced;

    /// <summary>An item link was opened: any page or program can do that, so all it does is show the item. A one-time code's only asks for the login it goes in.</summary>
    public void OpenLink(string link)
    {
        var code = Ffi.CodeSetup(link) != null;
        if (!code && link.StartsWith("otpauth:", StringComparison.OrdinalIgnoreCase)) { Say(L("That isn't a one-time code setup.")); return; }
        if (!code && Core.OpenItemLink(link) is ItemLink.Invalid) { Say(L("That isn’t a link to an item in Plaintext.")); return; }
        (Link, linkSynced) = (link, false);
        Notify();
    }

    /// <summary><see cref="Link"/> when it's a one-time code's (DESIGN "One-time code links"), once, to ask which login it goes in. Null while locked.</summary>
    public string? TakeCode()
    {
        if (Link is not { } link || Locked || Ffi.CodeSetup(link) == null) return null;
        Link = null;
        return link;
    }

    /// <summary>
    /// The item <see cref="Link"/> leads to, once, to show now. Null when there's none to show: locked, not on this PC yet
    /// (one sync is asked for it, and each redraw asks here again), or not in any vault here, which it then says.
    /// </summary>
    public ItemSummary? TakeLink()
    {
        if (Link is not { } link || Locked) return null;
        if (Core.OpenItemLink(link) is ItemLink.Found found) { Link = null; return found.Item; }
        if (!linkSynced) { linkSynced = true; SyncAll(); return null; }
        if (Syncing) return null;
        Link = null;
        Say(L("That link’s item isn’t in your vaults here. It may have been deleted or moved, or its vault isn’t shared with you."));
        return null;
    }

    /// <summary>The link in the arguments the app was started with (the portable zip's; Windows gives the MSIX the link itself). The first one: a code's link can name Plaintext too.</summary>
    public static string? LinkIn(string arguments)
    {
        var at = new[] { "plaintext:", "otpauth:" }.Select(s => arguments.IndexOf(s, StringComparison.OrdinalIgnoreCase)).Where(i => i >= 0).DefaultIfEmpty(-1).Min();
        return at < 0 ? null : arguments[at..].Trim('"', ' ');
    }

    public void CopyLink(ItemRef r)
    {
        try { clipboard.Copy(Ffi.ItemLink(r.Vault, r.Item), sensitive: false); }
        catch (Exception) { Flash(CopyFailed); return; }
        Flash(L("Link copied. It opens this item only for people who already have its vault."), @long: true);
    }

    /// <summary>Link another item of the same vault to this one, or take the link off.</summary>
    public void SetRelated(ItemRef r, string other, bool on) => Act($"related/{r.Key}/{other}", async () =>
    {
        await Call(c => c.SetRelated(r.Account, r.Vault, r.Item, [other], on));
        Reload();
    });

    // ----- Vaults -----

    /// <summary>A new vault in <paramref name="account"/>, shown once it's made: by <paramref name="open"/> where a page may be in the list's place.</summary>
    public void CreateVault(string account, string name, Action<Filter>? open = null) => Act("vault/new/" + account, async () =>
    {
        var e = epoch;
        var id = await Call(c => c.CreateVault(account, name));
        if (epoch != e) return;
        (open ?? SetFilter)(new Filter.Vault(account, id));
        Flash(Lf("Created {name}", ("name", Text.VaultName(name.Trim()))));
    });

    public void RenameVault(string account, string vault, string name) => Act($"vault/{account}/{vault}", async () =>
    {
        await Call(c => c.RenameVault(account, vault, name));
        Reload();
    });

    /// <summary>
    /// What leaving would do, to confirm (see <see cref="Leave"/>); null when locked meanwhile, when the vault is gone (a
    /// second click, a sync), or while the same check already runs.
    /// </summary>
    public async Task<LeaveCheck?> LeaveCheck(string account, string vault)
    {
        var key = $"leave/{account}/{vault}";
        if (!Running.Add(key)) return null;
        Notify();
        var e = epoch;
        try
        {
            var c = await Call(c => c.LeaveCheck(account, vault));
            var here = Vault(account, vault) != null || Account(account)?.ProblemVaults.Contains(vault) == true;
            return epoch == e && here ? c : null;
        }
        finally { Running.Remove(key); Notify(); }
    }

    /// <summary>Stop using a vault, with your agents. The server deletes it if nobody else uses it.</summary>
    public void Leave(string account, string vault, string? name, bool deletes = false) => Act($"vault/{account}/{vault}", async () =>
    {
        var e = epoch;
        // A problem about the vault on the banner goes with it (the client drops them all).
        var shown = Banner;
        var wasProblem = IsProblem(shown);
        try { await Call(c => c.LeaveVault(account, vault)); }
        catch (Exception) when (epoch == e)
        {
            // The server may have taken the leave before a local save failed.
            AfterLeave();
            throw;
        }
        if (epoch != e) return;
        AfterLeave();
        if (wasProblem && Banner == shown && !IsProblem(shown)) { Banner = null; ShowProblems(); }
        Flash(name == null ? L("Left the vault") : deletes ? Lf("Deleted {name}", ("name", Text.VaultName(name))) : Lf("Left {name}", ("name", Text.VaultName(name))));

        void AfterLeave()
        {
            Reload();
            if (Filter is Filter.Vault v && v.Account == account && v.Id == vault && Vault(account, vault) == null) SetFilter(new Filter.All());
        }
    });

    bool IsProblem(string? b) => b != null && Accounts.Any(a => a.Problems.Any(p => Text.Problem(p) == b));

    /// <summary>
    /// The vault the banner's sync problem is about, which the banner then offers to leave, or (<c>Unsent</c>) whose
    /// changes this PC can't send any more, which it offers to review and drop.
    /// </summary>
    public (string Account, string Vault, bool Unsent)? BannerVault()
    {
        if (Banner == null) return null;
        foreach (var a in Accounts)
            for (var i = 0; i < a.Problems.Length; i++)
            {
                if (Text.Problem(a.Problems[i]) != Banner) continue;
                if (i < a.ProblemVaults.Length && a.ProblemVaults[i] is string v) return (a.Id, v, false);
                if (i < a.ProblemUnsent.Length && a.ProblemUnsent[i] is string u) return (a.Id, u, true);
            }
        return null;
    }

    /// <summary>
    /// What dropping a vault's unsent changes would lose, to confirm (see <see cref="DiscardChanges"/>); null when locked
    /// meanwhile, when the warning about them went (a sync sent them, or they were dropped), or while the same check runs.
    /// </summary>
    public async Task<UnsentChanges?> UnsentChanges(string account, string vault)
    {
        var key = $"unsent/{account}/{vault}";
        if (!Running.Add(key)) return null;
        Notify();
        var e = epoch;
        try
        {
            var c = await Call(c => c.UnsentChanges(account, vault));
            return epoch == e && Account(account)?.ProblemUnsent.Contains(vault) == true ? c : null;
        }
        finally { Running.Remove(key); Notify(); }
    }

    /// <summary>Drop the changes to a vault this PC can't send any more: it's downloaded again, and its warning goes.</summary>
    public void DiscardChanges(string account, string vault) => Act($"vault/{account}/{vault}", async () =>
    {
        var e = epoch;
        var shown = Banner;
        var wasProblem = IsProblem(shown);
        var n = await Call(c => c.DiscardChanges(account, vault));
        if (epoch != e) return;
        Reload();
        if (wasProblem && Banner == shown && !IsProblem(shown)) { Banner = null; ShowProblems(); }
        Flash(n == 0 ? L("Nothing was left to drop") : Lf("Dropped {n} unsent changes", ("n", n)));
    });

    /// <summary>
    /// Vaults an item in <paramref name="r"/> can move to: writable ones, of any account, but its own. A vault shared
    /// with two of your accounts shows once, through the item's account if it can.
    /// </summary>
    public IEnumerable<VaultInfo> MoveTargets(ItemRef r) => MoveTargets(new[] { r });

    /// <summary>Vaults several items can move to: every writable one (each one already there is skipped), or for one item all but its own.</summary>
    public IEnumerable<VaultInfo> MoveTargets(IReadOnlyList<ItemRef> refs) =>
        Vaults.Where(v => v.Role is Role role && role != Role.Reader && !(refs.Count == 1 && v.Id == refs[0].Vault))
            .GroupBy(v => v.Id).Select(g => g.FirstOrDefault(v => v.AccountId == refs[0].Account) ?? g.First());

    /// <summary>Move an item to another vault (another account's too); <paramref name="moved"/> gets where it is now.</summary>
    public void Move(ItemRef r, VaultInfo to, Action<ItemRef>? moved = null) => Act("move/" + r.Key, async () =>
    {
        var e = epoch;
        string nid;
        try { nid = await Call(c => c.MoveItem(r.Account, r.Vault, r.Item, to.AccountId, to.Id)); }
        catch (Exception) when (epoch == e)
        {
            // The new copy may have landed before removing the old one failed.
            Reload();
            throw;
        }
        if (epoch != e) return;
        Reload();
        moved?.Invoke(new ItemRef(to.AccountId, to.Id, nid));
        Flash(Lf("Moved to {vault}", ("vault", Text.VaultName((Vault(to.AccountId, to.Id) ?? to).Name))));
    });

    // ----- Attachments -----

    /// <summary>The largest attachment the server takes: its 64 MB limit is on the sealed file, a little bigger.</summary>
    public static readonly long MaxFile = (long)Ffi.MaxAttachment();

    /// <summary>Where opened attachments are decrypted for another app: one folder per account, wiped on lock and sign-out.</summary>
    public readonly string OpenDir;

    /// <summary>
    /// How long opened attachments outlast a lock that kept them (switching apps with "lock immediately"): the shortest
    /// timed auto-lock, so the strictest setting never keeps a decrypted file longer than "after 1 minute" would.
    /// </summary>
    public TimeSpan KeepOpened { get; set; } = TimeSpan.FromMinutes(1);

    long wipeAt;

    /// <summary>
    /// After a lock that kept opened attachments, wipe them once <see cref="KeepOpened"/> is up, unless Plaintext
    /// unlocked or a newer lock took over. It runs even if nobody comes back to Plaintext.
    /// </summary>
    async Task WipeLater(long at)
    {
        await Task.Delay(KeepOpened);
        if (wipeAt == at && Locked) WipeOpened();
    }

    /// <summary>Opened attachments an app held open when they were wiped: tried again as often as <see cref="KeepOpened"/>, locked or not, until they're gone.</summary>
    readonly HashSet<string> held = [];
    bool wiping;

    /// <summary>Delete opened attachments, one account's or all; one an app still holds open is tried again until it's gone.</summary>
    public void WipeOpened(string? account = null)
    {
        var dir = account == null ? OpenDir : Path.Combine(OpenDir, account);
        // Never throws: a lock runs this before it locks, and an unreadable folder mustn't stop that.
        try
        {
            if (Directory.Exists(dir))
            {
                foreach (var f in Directory.EnumerateFiles(dir, "*", SearchOption.AllDirectories)) if (!DeleteOpened(f)) held.Add(f);
                foreach (var d in Directory.EnumerateDirectories(dir, "*", SearchOption.AllDirectories).Reverse().Append(dir)) try { Directory.Delete(d); } catch (Exception) { }
            }
        }
        catch (Exception) { }
        if (held.Count > 0 && !wiping) _ = RetryHeld();
    }

    /// <summary>Delete one opened attachment now, or as soon as whatever holds it (an antivirus scan, say) lets go.</summary>
    void WipeOpenedFile(string path)
    {
        if (DeleteOpened(path)) return;
        held.Add(path);
        if (!wiping) _ = RetryHeld();
    }

    async Task RetryHeld()
    {
        wiping = true;
        try
        {
            while (held.Count > 0)
            {
                await Task.Delay(KeepOpened);
                foreach (var f in held.ToList())
                {
                    if (!DeleteOpened(f)) continue;
                    held.Remove(f);
                    // Its own folder; the account's stays for the next wipe, as an attachment may be opening there now.
                    try { Directory.Delete(Path.GetDirectoryName(f)!); } catch (Exception) { }
                }
            }
        }
        finally { wiping = false; }
    }

    /// <summary>False while an app holds it open. Opened attachments are read-only, which Windows' delete refuses.</summary>
    static bool DeleteOpened(string path)
    {
        try
        {
            File.SetAttributes(path, FileAttributes.Normal);
            File.Delete(path);
        }
        catch (Exception) { }
        if (!File.Exists(path)) return true;
        try { File.SetAttributes(path, FileAttributes.ReadOnly); } catch (Exception) { } // still not for editing
        return false;
    }

    public void Attach(ItemRef r, string path) => Act("attach/" + r.Key, async () =>
    {
        var name = Path.GetFileName(path);
        var bytes = await Task.Run(() =>
        {
            try
            {
                if (new FileInfo(path).Length > MaxFile) throw new UserError(L("Attachments can be up to 64 MB."));
                return File.ReadAllBytes(path);
            }
            catch (Exception x) when (x is IOException or UnauthorizedAccessException) { throw new UserError(L("Couldn't read that file. Check that no other app has it open, then try again.")); }
        });
        var e = epoch;
        try { await Call(c => c.AttachFile(r.Account, r.Vault, r.Item, name, bytes)); }
        finally { CryptographicOperations.ZeroMemory(bytes); }
        if (epoch != e) return;
        Reload();
        Flash(Lf("Attached {name}", ("name", name)));
    });

    public void RemoveFile(ItemRef r, FileData f) => Act("file/" + f.Id, async () =>
    {
        await Call(c => c.RemoveFile(r.Account, r.Vault, r.Item, f.Id));
        Reload();
    });

    /// <summary>Decrypt an attachment into its own new folder and hand its path to <paramref name="open"/>.</summary>
    public void OpenFile(ItemRef r, FileData f, Action<string> open) => Act("open/" + f.Id, async () =>
    {
        var e = epoch;
        var bytes = await Call(c => c.DownloadFile(r.Account, r.Vault, r.Item, f.Id));
        try
        {
            // Locked or signed out while downloading: nothing goes on disk.
            if (epoch != e || Locked || KnownAccount(r.Account) == null) return;
            var path = Path.Combine(OpenDir, r.Account, Ffi.NewItemId(), Text.FileName(f.Name));
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                await WriteFile(path, bytes);
                // Read-only, as Android grants only reading: an edit saved here would go with the next wipe, unannounced.
                File.SetAttributes(path, FileAttributes.ReadOnly);
            }
            catch (Exception x) when (x is IOException or UnauthorizedAccessException) { throw new UserError(L("Couldn't open the attachment on this PC.")); }
            // Locked or signed out while writing: the wipe may have run before the file was there.
            if (epoch != e || Locked || KnownAccount(r.Account) == null) { WipeOpenedFile(path); return; }
            open(path);
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    });

    /// <summary>Save an attachment where the person chose.</summary>
    public void SaveFile(ItemRef r, FileData f, string path) => Act("save/" + f.Id, async () =>
    {
        var e = epoch;
        byte[] bytes;
        try { bytes = await Call(c => c.DownloadFile(r.Account, r.Vault, r.Item, f.Id)); }
        catch (Exception) { Unpicked(path); throw; }
        try
        {
            if (epoch != e || Locked) { Unpicked(path); return; }
            try { await WriteFile(path, bytes); }
            catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Unpicked(path); throw new UserError(L("Couldn't save the file there. Try another place.")); }
            Flash(Lf("Saved {name}", ("name", f.Name)));
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    });

    /// <summary>An item's private key (Save private key…) to where the Save dialog said.</summary>
    public void SaveKey(string name, string key, string path) => Act("save/ssh", async () =>
    {
        if (Locked) { Unpicked(path); return; }
        try { await File.WriteAllTextAsync(path, key); }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Unpicked(path); throw new UserError(L("Couldn't save the file there. Try another place.")); }
        Flash(Lf("Saved {name}", ("name", name)));
    });

    /// <summary>
    /// Write a file that came from a vault, marked as downloaded from the internet (it may come from whoever shares the
    /// vault), so Windows checks it before it runs and Office opens it in Protected View.
    /// </summary>
    static async Task WriteFile(string path, byte[] bytes)
    {
        await File.WriteAllBytesAsync(path, bytes);
        if (OperatingSystem.IsWindows()) try { await File.WriteAllTextAsync(path + ":Zone.Identifier", "[ZoneTransfer]\r\nZoneId=3\r\n"); } catch (Exception) { }
    }

    /// <summary>A save dropped after its Save dialog: Windows may have made the file already, empty, so it goes.</summary>
    static void Unpicked(string path)
    {
        try { if (new FileInfo(path) is { Exists: true, Length: 0 }) File.Delete(path); }
        catch (Exception) { }
    }

    // ----- Import and export -----

    /// <summary>An import's warning that came back while locked, for after its account unlocks.</summary>
    (string Account, string Text)? heldWarning;

    /// <summary>An import is on its way to the server: importing the file again would add its items twice.</summary>
    public bool Importing => Running.Contains("import");

    /// <summary>The file to import, whole; what to say instead when it can't be read or is too big to be an export.</summary>
    static Task<byte[]> ReadImport(string path) => Task.Run(() =>
    {
        try
        {
            using var f = File.OpenRead(path);
            if (f.Length > Imports.Max) throw new UserError(L("That file is over 1 GB, too big to be an export. Check that you picked the right one."));
            var data = new byte[f.Length];
            try { f.ReadExactly(data); }
            catch (Exception) { CryptographicOperations.ZeroMemory(data); throw; }
            return data;
        }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException) { throw new UserError(L("Couldn't read that file. Check that no other app has it open, then try again.")); }
    });

    /// <summary>What importing the file at <paramref name="path"/> would do, before anything is written: each vault in it, with its counts and where it goes.</summary>
    public async Task<ImportPart[]> ImportPreview(string account, ImportFormat format, string path)
    {
        var bytes = await ReadImport(path);
        try { return await Call(c => c.ImportPreview(account, format, bytes)); }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    }

    /// <summary>
    /// Import a 1Password, Bitwarden, CSV or Credential Exchange export into <paramref name="account"/>: into
    /// <paramref name="vault"/>, or with null into its vaults of the same names (Credential Exchange's into the default
    /// vault), telling <paramref name="watch"/> how it goes. <paramref name="done"/> gets the outcome, or what to say
    /// instead, unless a lock came first, and says whether it showed it. A lock doesn't stop an import already sent, so
    /// it says what happened rather than dropping the result, since importing again adds the items twice.
    /// </summary>
    public void Import(string account, ImportFormat format, string path, string? vault = null, ImportWatch? watch = null, Func<ImportResult?, string?, bool>? done = null) => Act("import", async () =>
    {
        var e = epoch;
        byte[] bytes;
        // The file changed since the Import dialog read it (deleted, moved, grown).
        try { bytes = await ReadImport(path); }
        // The dialog waits for done, so every failure goes there (out of memory for a big file, say).
        catch (Exception x) when (done != null && epoch == e) { if (!done(null, Text.Error(x))) Show(x); return; }
        ImportResult r;
        try
        {
            if (epoch != e) return; // locked before anything was sent
            var w = watch ?? new ImportWatch();
            r = await Call(c => c.ImportItemsWithProgress(account, format, bytes, vault, w));
        }
        // A lock doesn't stop an import already sent: say so, as the lock screen otherwise says nothing about it.
        catch (PlaintextException.Locked) when (epoch != e)
        {
            if (!Locked) Reload();
            Warn(L("Plaintext locked during the import, so some of it may be missing. Check your items before importing that file again, and keep the file until then."));
            return;
        }
        catch (Exception x) when (done != null && epoch == e)
        {
            if (x is PlaintextException.SignedOut) Reload();
            if (!done(null, Text.Error(x))) Show(x);
            return;
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
        var imported = Lf("Plaintext imported {n} items before it locked.", ("n", r.Items));
        if (epoch != e)
        {
            if (!Locked) Reload();
            // The lock screen names nothing from the vault, so the warning (which may name attachments) waits for the unlock.
            if (Locked && r.Warning != null) heldWarning = (account, r.Warning);
            Warn(r.Warning == null ? imported
                : Locked ? imported + " " + L("Unlock it for a note about the import, and keep that file until then.")
                : imported + " " + Lookup(r.Warning));
            return;
        }
        Saved(() => Store.Imported = true); // Getting started's import step is done
        Reload();
        if (done?.Invoke(r, null) == true) return;
        Flash(Lf("Imported {n} items.", ("n", r.Items)));
        if (r.Warning != null) Warn(Lookup(r.Warning));
    });

    /// <summary>
    /// Unencrypted Bitwarden JSON of one vault, one account or every open one, written where <paramref name="pick"/>
    /// says. Made before the Save dialog opens, so a failure never leaves a file; a lock meanwhile drops it.
    /// </summary>
    public void Export(string? account, string? vault, Func<Task<string?>> pick) => Act("export", async () =>
    {
        var e = epoch;
        var bytes = await Call(c => c.ExportItems(account, vault));
        try
        {
            var path = await pick();
            if (path == null) return;
            if (epoch != e || Locked) { Unpicked(path); return; }
            try { await File.WriteAllBytesAsync(path, bytes); }
            catch (Exception x) when (x is IOException or UnauthorizedAccessException) { Unpicked(path); throw new UserError(L("Couldn't save the file there. Try another place.")); }
            Flash(L("Exported"));
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    });

    // ----- Watchtower -----

    int breachRun;
    /// <summary>Counts already looked up since the last lock, by the password's SHA-256, so checking again after an edit asks only about the new password.</summary>
    readonly System.Collections.Concurrent.ConcurrentDictionary<string, ulong> breachSeen = new();

    /// <summary>Moved by every change of <see cref="SetSiteIcons"/>, so the icons on screen go and a fetch still running keeps nothing.</summary>
    public int IconRun { get; private set; }

    /// <summary>Settings' "Website icons": off deletes the icons fetched so far and asks no site again.</summary>
    public void SetSiteIcons(bool on)
    {
        // Rust first: off deletes the icons kept even if saving the setting fails.
        Core.SetSiteIcons(on);
        IconRun++;
        Store.SiteIcons = on;
        Version++;
        Notify();
    }

    public void SetBreachCheck(bool on)
    {
        Store.BreachCheck = on;
        breachRun++;
        BreachChecking = false;
        Breached = new Dictionary<string, ulong>();
        BreachChecked = false;
        breachSeen.Clear();
        BreachError = null;
        Version++;
        Notify();
        if (on) CheckBreaches();
        else
        {
            Core.ForgetBreachedSites();
            Reload();
        }
    }

    /// <summary>Ask Have I Been Pwned about every password: only the first 5 characters of each one's SHA-1 leave this PC. Its list of breached sites comes whole, once a day.</summary>
    public async void CheckBreaches()
    {
        if (BreachChecking || Locked) return;
        var run = ++breachRun;
        BreachChecking = true;
        BreachChecked = false; // until this one finishes: a failed one is tried again on the next visit
        BreachError = null;
        Version++; // Watchtower redraws with its spinner
        Notify();
        var e = epoch;
        try
        {
            static async Task<T> Ask<T>(Func<T> ask)
            {
                try { return await Task.Run(ask); }
                catch (PlaintextException.Network) { throw new UserError(L("Couldn’t reach Have I Been Pwned, so the breach check didn’t finish. Check your connection and try again.")); }
            }
            var found = new Dictionary<string, ulong>();
            foreach (var s in await Task.Run(() => Core.BreachItems()))
            {
                if (run != breachRun) return; // locked, or turned off and on again
                var r = new ItemRef(s.AccountId, s.VaultId, s.Id);
                // Read now, not when listed: one that has become the account password meanwhile is skipped too.
                if (await Task.Run(() => Core.BreachPassword(r.Account, r.Vault, r.Item)) is not { } pw) continue;
                if (run != breachRun) return; // locked while it was read
                var hash = Convert.ToHexString(SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(pw)));
                if (!breachSeen.TryGetValue(hash, out var n))
                {
                    // Stops at the first failed lookup: offline, each of the rest would wait out its own timeout.
                    n = await Ask(() => Ffi.BreachCount(pw));
                    if (run != breachRun) return; // and a lock meanwhile cleared what was seen: nothing outlasts it
                    breachSeen[hash] = n;
                }
                if (n > 0) found[r.Key] = n;
            }
            // Locked meanwhile, or turned off: the count would be short or unwanted.
            if (run != breachRun || epoch != e || !Store.BreachCheck) return;
            (Breached, BreachChecked) = (found, true);
            // Last, so the passwords are checked without it too.
            await Ask(() => { Core.LoadBreachedSites(); return true; });
            if (run == breachRun) Reload();
        }
        catch (Exception x) { if (run == breachRun && epoch == e) BreachError = Text.Error(x); }
        finally
        {
            if (run == breachRun)
            {
                BreachChecking = false;
                Version++;
                Notify();
            }
        }
    }

    /// <summary>
    /// Watchtower's "Change": a new password goes into the item's history first (so leaving for the site, which can
    /// lock Plaintext, can't lose it), then <paramref name="edit"/> opens the editor with it.
    /// </summary>
    public void ChangePassword(ItemRef r, Action<ItemData> edit) => Act("change/" + r.Key, async () =>
    {
        var e = epoch;
        var pw = GenOptions.For(Store, GenScope.Item, prefill: true);
        await Call(c => c.KeepPassword(r.Account, r.Vault, r.Item, pw));
        if (epoch != e) return;
        Reload();
        if (Item(r) is { } data) edit(data with { Password = pw });
    });

    /// <summary>
    /// Copy one field of an item from the list, or from Quick Access (<paramref name="quick"/>): "username", "password" or
    /// "totp". False when the clipboard didn't take it.
    /// </summary>
    public bool CopyField(ItemRef r, string which, bool quick = false) => Item(r) is not { } d || CopyField(d, which, quick);

    /// <summary>Copy a field of <paramref name="d"/>: the item, or an earlier version on screen.</summary>
    public bool CopyField(ItemData d, string which, bool quick = false)
    {
        Func<string, string, bool, bool> put = quick ? Copy : CopyValue;
        var code = which == "totp" ? Ffi.TotpCode(d.Totp) : null;
        if (which == "totp" && code == null && d.Totp.Length > 0) Flash(L("That one-time code setting isn’t valid."));
        return which switch
        {
            "username" => d.Username.Length == 0 || put(d.Username, L("Username"), false),
            "totp" => code == null || put(code.Code, L("One-time code"), true),
            _ => d.Password.Length == 0 || put(d.Password, L("Password"), true),
        };
    }
}
