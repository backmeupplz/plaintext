using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>An account this device knows, signed in or not.</summary>
internal sealed record KnownAccount(string Id, string Server, string Username)
{
    /// <summary><c>vault.example.com:8443</c> for <c>https://vault.example.com:8443</c>.</summary>
    public string Host => Text.Host(Server);
    public string Name => $"{Username}@{Host}";
}

/// <summary>Seals bytes to this Windows user (DPAPI in the app, a stand-in in tests).</summary>
internal interface IProtector
{
    byte[] Protect(byte[] data);
    byte[] Unprotect(byte[] data);
}

/// <summary>
/// What this device keeps, in one JSON file in the user's local app data (never roamed):
/// - the known accounts (id, server, username) and the settings, in the clear;
/// - each account's Secret Key, sealed with DPAPI to this Windows user, so the password alone unlocks here
///   (like Android's Keystore key that needs no authentication);
/// - each account's Windows Hello session (token and Account Key), sealed with AES-GCM under a key only a Windows
///   Hello signature recreates, so opening it needs the face, fingerprint or PIN, and that sealed again with DPAPI. The
///   Hello key comes from an RSA signature, which a quantum computer could forge from its public key; DPAPI's AES on top
///   keeps the session shut to anyone who copies the file without this Windows user's logon. The password itself is
///   never stored.
/// </summary>
internal sealed class Store
{
    readonly string path;
    readonly IProtector protector;
    readonly JsonObject o;
    readonly object gate = new();

    public Store(string dir, IProtector protector)
    {
        Directory.CreateDirectory(dir);
        path = Path.Combine(dir, "plaintext.json");
        this.protector = protector;
        // Only a missing file starts empty. One that doesn't parse is moved aside, not overwritten: it holds the sealed
        // Secret Keys. Any other read error stops here rather than let the next write replace the file, after a few
        // tries: a backup, sync or antivirus tool may hold it for a moment.
        try { o = JsonNode.Parse(Read(path)) as JsonObject ?? throw new JsonException("Not an object."); }
        catch (FileNotFoundException) { o = new JsonObject(); }
        catch (JsonException)
        {
            MovedAside = $"{path}.damaged-{DateTime.UtcNow:yyyyMMddHHmmss}";
            File.Move(path, MovedAside);
            o = new JsonObject();
        }
        Rewrap();
    }

    /// <summary>
    /// Sessions stored before the DPAPI layer (0.1.5 and earlier) get it now: it needs no Windows Hello prompt, and a
    /// session Windows Hello keeps may otherwise go unsaved for months. One that isn't base64 stays as it is, damaged.
    /// </summary>
    void Rewrap()
    {
        var wrap = new List<(string, JsonNode?)>();
        foreach (var (k, v) in o)
        {
            if (!k.StartsWith("session.", StringComparison.Ordinal) || v is not JsonValue jv || !jv.TryGetValue<string>(out var old) || old.StartsWith(Wrapped, StringComparison.Ordinal)) continue;
            try { wrap.Add((k, Wrapped + Convert.ToBase64String(protector.Protect(Convert.FromBase64String(old))))); }
            catch (Exception) { /* damaged, or DPAPI unusable: read as before */ }
        }
        if (wrap.Count == 0) return;
        try { Set([.. wrap]); }
        catch (Exception) { /* a locked or full disk: the next start tries again, and reading still works */ }
    }

    static string Read(string path)
    {
        for (var i = 0; ; i++)
        {
            try { return File.ReadAllText(path); }
            catch (Exception e) when (e is (IOException or UnauthorizedAccessException) and not FileNotFoundException && i < 4) { Thread.Sleep(500); }
        }
    }

    /// <summary>Where a settings file that didn't parse was moved at start, or null.</summary>
    public string? MovedAside { get; }

    T Get<T>(string key, T fallback)
    {
        lock (gate)
        {
            try { return o[key] is JsonNode n ? n.GetValue<T>() : fallback; }
            catch (Exception e) when (e is InvalidOperationException or FormatException) { return fallback; }
        }
    }

    void Set(string key, JsonNode? value) => Set((key, value));

    /// <summary>Several values in one write, so a failed one changes none of them on disk.</summary>
    void Set(params (string Key, JsonNode? Value)[] values)
    {
        lock (gate)
        {
            foreach (var (key, value) in values) if (value is null) o.Remove(key); else o[key] = value;
            // Written whole, then moved over the old file: a crash mid-write never leaves half a file.
            var tmp = path + ".tmp";
            using (var f = new FileStream(tmp, FileMode.Create, FileAccess.Write))
            {
                f.Write(Encoding.UTF8.GetBytes(o.ToJsonString()));
                f.Flush(flushToDisk: true); // on disk before the move, so a power cut leaves the old file or the new one
            }
            File.Move(tmp, path, overwrite: true);
        }
    }

    // ----- Accounts and settings -----

    public IReadOnlyList<KnownAccount> Known
    {
        get
        {
            lock (gate)
            {
                if (o["accounts"] is not JsonArray a) return [];
                return a.OfType<JsonObject>().Select(x => new KnownAccount(
                    (string?)x["id"] ?? "", (string?)x["server"] ?? "", (string?)x["username"] ?? "")).Where(k => k.Id != "").ToList();
            }
        }
        set => Set("accounts", new JsonArray(value.Select(k => (JsonNode)new JsonObject { ["id"] = k.Id, ["server"] = k.Server, ["username"] = k.Username }).ToArray()));
    }

    /// <summary>0: as soon as Plaintext is left; -1: no idle time, only when Windows locks or the PC sleeps.</summary>
    public int AutoLockMinutes { get => Get("autoLockMinutes", 10); set => Set("autoLockMinutes", value); }
    public int ClipboardSeconds { get => Get("clipboardSeconds", 90); set => Set("clipboardSeconds", value); }
    /// <summary>Copying an item's value minimizes the window (<see cref="Model.ValueCopied"/>).</summary>
    public bool MinimizeAfterCopy { get => Get("minimizeAfterCopy", false); set => Set("minimizeAfterCopy", value); }
    /// <summary>Unlocked because a paired browser asked, the window goes back to where it was (<see cref="IClientPrompts.StepAside"/>).</summary>
    public bool StepAside { get => Get("stepAside", true); set => Set("stepAside", value); }
    /// <summary>The paired browsers' passkeys, where Plaintext can't be Windows' passkey manager (<see cref="IClientPrompts.AnswersPasskeys"/>).</summary>
    public bool BrowserPasskeys { get => Get("browserPasskeys", true); set => Set("browserPasskeys", value); }
    /// <summary>A passkey picked in the paired browser's own list signs in without the prompt (Core/ClientPasskeys.cs).</summary>
    public bool TrustsPickedPasskeys { get => Get("trustsPickedPasskeys", false); set => Set("trustsPickedPasskeys", value); }
    /// <summary>The portable zip looks for newer versions, and downloads them when Scoop installed it (App/Updater.cs).</summary>
    public bool LookForUpdates { get => Get("lookForUpdates", true); set => Set("lookForUpdates", value); }
    /// <summary>Unlocking with Windows Hello, when this PC has it.</summary>
    public bool Hello { get => Get("hello", true); set => Set("hello", value); }
    /// <summary>The sidebar's Categories are open, listing each kind of item.</summary>
    public bool CategoriesOpen { get => Get("categoriesOpen", false); set => Set("categoriesOpen", value); }
    /// <summary>What's folded away in the sidebar and the vault menu, each open at first: accounts by their ids, and "tags".</summary>
    public IReadOnlyList<string> Folded => Get("folded", "").Split(',', StringSplitOptions.RemoveEmptyEntries);
    public void Fold(string part, bool folded) => Set("folded", string.Join(',', Folded.Where(x => x != part).Concat(folded ? [part] : Array.Empty<string>())));
    public bool SortRecent { get => Get("sortRecent", false); set => Set("sortRecent", value); }
    /// <summary>A new login starts with "Fill only on this subdomain" on.</summary>
    public bool NewExact { get => Get("newExact", true); set => Set("newExact", value); }
    /// <summary>Settings' "Website icons": each site's own icon, asked from that site (DESIGN.md "Website icons").</summary>
    public bool SiteIcons { get => Get("siteIcons", true); set => Set("siteIcons", value); }
    /// <summary>Keep the window out of screenshots, recordings and screen sharing.</summary>
    public bool HideFromCapture { get => Get("hideFromCapture", true); set => Set("hideFromCapture", value); }
    /// <summary>Closing the window leaves Plaintext in the notification area, so Quick Access still opens.</summary>
    public bool KeepInTray { get => Get("keepInTray", true); set => Set("keepInTray", value); }
    /// <summary>
    /// With <see cref="KeepInTray"/>, closing the window also locks. Off by default, as on Linux: that lock locked every paired
    /// browser too, though Plaintext was still running to answer them. The idle time, Windows locking and sleep still lock.
    /// </summary>
    public bool LockOnClose { get => Get("lockOnClose", false); set => Set("lockOnClose", value); }
    /// <summary>Quick Access's shortcut in every app: "Ctrl+Shift+Space", "Ctrl+Alt+Space" or "Off".</summary>
    public string QuickAccessKey { get => Get("quickAccessKey", "Ctrl+Shift+Space"); set => Set("quickAccessKey", value); }
    public string LinkPage { get => Get("linkPage", ""); set => Set("linkPage", value); }
    /// <summary>Watchtower asks Have I Been Pwned about each password (opt-in).</summary>
    public bool BreachCheck { get => Get("breachCheck", false); set => Set("breachCheck", value); }
    /// <summary>Settings → Language: one of L10n.Languages' codes, or "" to follow Windows. Applies at the next start.</summary>
    public string Language { get => Get("language", ""); set => Set("language", value); }
    /// <summary>The item list's width as last dragged (px), or 0: a quarter of the window (UI.md "List width").</summary>
    public double ListWidth { get => Get("listWidth", 0.0); set => Set("listWidth", value); }
    /// <summary>The item last selected (<see cref="ItemRef.Key"/>), selected again at the next launch.</summary>
    public string LastItem { get => Get("lastItem", ""); set => Set("lastItem", value); }
    /// <summary>Getting started's import step is done: an import, or its ✕.</summary>
    public bool Imported { get => Get("imported", false); set => Set("imported", value); }
    /// <summary>Getting started's browser step was dismissed with its ✕.</summary>
    public bool BrowserDismissed { get => Get("browserDismissed", false); set => Set("browserDismissed", value); }

    /// <summary>The language setting, read straight from plaintext.json before anything else opens it ("" when there is none).</summary>
    public static string ReadLanguage(string dir)
    {
        try { return (string?)JsonNode.Parse(File.ReadAllText(Path.Combine(dir, "plaintext.json")))?["language"] ?? ""; }
        catch (Exception) { return ""; } // missing, damaged or held by another app: Store itself says so later
    }

    public IReadOnlyList<string> RecentServers
    {
        get => Get("recentServers", "").Split('\n', StringSplitOptions.RemoveEmptyEntries);
        set => Set("recentServers", string.Join('\n', value.Take(5)));
    }

    public string? Raw(string key) => Get<string?>(key, null);
    public void SetRaw(string key, string? value) => Set(key, value);

    // ----- Secret Keys (DPAPI, no prompt) -----

    public void SaveSecretKey(string account, string secretKey) =>
        Set("sk." + account, Convert.ToBase64String(protector.Protect(Encoding.UTF8.GetBytes(secretKey))));

    public string? SecretKey(string account)
    {
        var s = Get<string?>("sk." + account, null);
        if (s == null) return null;
        try { return Encoding.UTF8.GetString(protector.Unprotect(Convert.FromBase64String(s))); }
        catch (Exception e) when (e is CryptographicException or FormatException) { return null; }
    }

    // ----- Windows Hello sessions -----

    public bool HasSession(string account) => Get<string?>("session." + account, null) != null;
    public bool AnySession() => Known.Any(k => HasSession(k.Id));

    /// <summary>Seal a session under <paramref name="key"/>, the 32 bytes a Windows Hello signature gives.</summary>
    public void SaveSession(string account, UnlockData u, byte[] key)
    {
        var body = JsonSerializer.SerializeToUtf8Bytes(new Dictionary<string, string>
        {
            ["token"] = u.Token,
            ["accountId"] = Convert.ToBase64String(u.AccountId),
            ["accountKey"] = Convert.ToBase64String(u.AccountKey),
        });
        var nonce = RandomNumberGenerator.GetBytes(12);
        var sealedBody = new byte[body.Length];
        var tag = new byte[16];
        using (var gcm = new AesGcm(key, 16)) gcm.Encrypt(nonce, body, sealedBody, tag, Encoding.UTF8.GetBytes(account));
        CryptographicOperations.ZeroMemory(body);
        Set("session." + account, Wrapped + Convert.ToBase64String(protector.Protect([.. nonce, .. tag, .. sealedBody])));
        // This session outlives locks and password unlocks now; one it replaces is ended by the next new session.
        var id = Ffi.SessionId(u.Token);
        var old = HelloSessionId(account);
        SaveSessionIds(account, (string[])[.. (old != null && old != id ? [old] : Array.Empty<string>()), .. SessionIds(account).Where(x => x != id)]);
        Set("helloSession." + account, id);
    }

    /// <summary>
    /// The account's sealed session, or null when none is stored. Throws <see cref="CryptographicException"/> when
    /// <paramref name="key"/> doesn't open it: Windows Hello was reset since, so its key is a different one. Throws
    /// <see cref="FormatException"/> when the stored value is damaged.
    /// </summary>
    public UnlockData? Session(string account, byte[] key)
    {
        var s = Get<string?>("session." + account, null);
        if (s == null) return null;
        byte[] raw;
        // One sealed before the DPAPI layer (0.1.5 and earlier) that the start couldn't wrap opens as it is.
        if (!s.StartsWith(Wrapped, StringComparison.Ordinal)) raw = Convert.FromBase64String(s);
        // DPAPI refusing it (another Windows user's file, say) isn't a reset Windows Hello either: it's dropped as damaged.
        else try { raw = protector.Unprotect(Convert.FromBase64String(s[Wrapped.Length..])); }
            catch (CryptographicException) { throw new FormatException("A stored session doesn't open for this Windows user."); }
        if (raw.Length < 28) throw new FormatException("A stored session is damaged."); // not a reset Windows Hello
        var body = new byte[raw.Length - 28];
        using (var gcm = new AesGcm(key, 16)) gcm.Decrypt(raw.AsSpan(0, 12), raw.AsSpan(28), raw.AsSpan(12, 16), body, Encoding.UTF8.GetBytes(account));
        try
        {
            var d = JsonSerializer.Deserialize<Dictionary<string, string>>(body)!;
            return new UnlockData(d["token"], Convert.FromBase64String(d["accountId"]), Convert.FromBase64String(d["accountKey"]));
        }
        finally { CryptographicOperations.ZeroMemory(body); }
    }

    /// <summary>Marks a session sealed with DPAPI over the Hello key's AES-GCM (base64 never has a colon).</summary>
    const string Wrapped = "dpapi:";

    /// <summary>The id of the session Windows Hello keeps for the account: no new session ends it.</summary>
    public string? HelloSessionId(string account) => Get<string?>("helloSession." + account, null);

    public void ForgetSession(string account)
    {
        // The session it kept is now one like any other: the next new one ends it.
        var id = HelloSessionId(account);
        Set(("session." + account, null), ("helloSession." + account, null),
            ("sessionIds." + account, id == null ? Get("sessionIds." + account, "") : string.Join(',', [id, .. SessionIds(account).Where(x => x != id)])));
    }

    public void ForgetAllSessions()
    {
        foreach (var k in Known) ForgetSession(k.Id);
    }

    public void Forget(string account) =>
        Set(("session." + account, null), ("helloSession." + account, null), ("sk." + account, null), ("sessionIds." + account, null),
            ("folded", string.Join(',', Folded.Where(x => x != account))));

    /// <summary>This device's sessions of the account that still need ending, newest (the current one) last.</summary>
    public IReadOnlyList<string> SessionIds(string account) => Get("sessionIds." + account, "").Split(',', StringSplitOptions.RemoveEmptyEntries);
    public void SaveSessionIds(string account, IEnumerable<string> ids) => Set("sessionIds." + account, string.Join(',', ids));
}
