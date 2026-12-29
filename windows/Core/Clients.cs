using System.Buffers.Text;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>The person chose the browser or a security key in a passkey's prompt (<see cref="IClientPrompts.PickPasskey"/>, <see cref="IClientPrompts.PlacePasskey"/>).</summary>
internal sealed class BrowserInstead : Exception;

/// <summary>What the app asks the person when a paired program wants something (the window's side).</summary>
internal interface IClientPrompts
{
    /// <summary>"Pair <paramref name="name"/>?", showing <paramref name="code"/>; true when the person chose Pair.</summary>
    Task<bool> Pair(string name, string code);
    /// <summary>Windows Hello (or, without it, the app's own dialog) showing <paramref name="message"/>; true when allowed.</summary>
    Task<bool> Allow(string message);
    /// <summary>As <see cref="Allow"/>, with <paramref name="detail"/> under it, and the window stays up until <see cref="Done"/>.</summary>
    Task<bool> Ask(string message, string? detail);
    /// <summary>The window goes back where it was, and the person to the app they were in.</summary>
    void Done();
    /// <summary>Bring up the window, locked, so the person can unlock Plaintext.</summary>
    void ShowUnlock();
    /// <summary>The request the window came up for ended without a prompt: it stays up, as the person may use it now.</summary>
    void KeepShown();
    /// <summary>Unlocked for the browser: the window goes back to the notification area, or minimizes, and the person to the browser.</summary>
    void StepAside();
    /// <summary>The window is on screen: not in the notification area, nor minimized.</summary>
    bool InSight { get; }
    /// <summary>The paired browsers' passkeys are answered here (ClientPasskeys.cs): Windows can't call this copy of Plaintext for them, and the person didn't turn it off.</summary>
    bool AnswersPasskeys { get; }
    /// <summary>After <see cref="Done"/> or <see cref="StepAside"/>: the browser has the keyboard again (or didn't get it in a moment). Its own prompt answers only a page in front.</summary>
    Task OutOfFront();
    /// <summary>Which of <paramref name="found"/> signs in, or -1 for a no; <paramref name="verify"/>: with Windows Hello, where it's set up. The window stays up until <see cref="Done"/>, as for the next two.</summary>
    Task<int> PickPasskey(string message, string detail, IReadOnlyList<PasskeyInfo> found, bool verify, CancellationToken ct);
    /// <summary>Where the new passkey <paramref name="r"/> asks for goes; null for a no.</summary>
    Task<PasskeyPlace?> PlacePasskey(WebauthnRequest r, string detail, bool verify, CancellationToken ct);
    /// <summary>Says there's one already; true once the person read it.</summary>
    Task<bool> PasskeyExists(string message, string detail, CancellationToken ct);
    /// <summary>A note from the notification area.</summary>
    void Notify(string text);
}

/// <summary>
/// A program paired with the app: the browser extension in one browser profile (<see cref="Cli"/> false), which may
/// only ask questions, or the CLI, which may only ask for a session. <see cref="Sig"/> holds, for each account open when
/// it paired, <c>account id=HMAC</c> of the rest under that account's Account Key, comma-separated: any program of this
/// Windows user can write <c>plaintext.json</c>, but only one holding an Account Key (the app unlocked, or a CLI with
/// the session the app lent it) can sign a pairing.
/// </summary>
internal sealed record Paired(string Id, string Name, string Hash, long Added, bool Cli = false, string? Sig = null);

/// <summary>
/// The other programs on this PC that use the app's vaults (DESIGN "Unlocking through the desktop app"): the browser
/// extension through its native-messaging host, and the CLI. Each pairs once, both sides showing the same code, and
/// every message then carries its pairing secret; an unpaired program gets nothing but a pairing prompt. A paired
/// browser is unlocked whenever the app is (once its pairing's signature checks out), with no prompt of its own. The
/// extension only asks questions (the shapes of Safari's handler: status, list, fill, item, totp), so no key or token
/// reaches the browser; the CLI asks for the app's session of one account, with a prompt every time.
/// </summary>
internal sealed partial class Clients(Model model, IClientPrompts prompts)
{
    /// <summary>Browsers take at most 1 MB from a host in one message.</summary>
    public const int MaxReply = 1024 * 1024;
    /// <summary>How long a question waits for the person to unlock the app or answer a prompt.</summary>
    public static TimeSpan Wait = TimeSpan.FromMinutes(2);
    const string Key = "pairedClients";

    /// <summary>Pairing id → the lock epoch its signature was checked in, and the pairing as it was checked: any lock since checks it again.</summary>
    readonly Dictionary<string, (int Epoch, Paired P)> unlocked = [];
    /// <summary>Pairings whose prompt is up, by id: the person's answer, which <c>pairWait</c> waits for.</summary>
    readonly Dictionary<string, Task> pending = [];
    /// <summary>One prompt at a time: Windows Hello shows one, and a second dialog can't open over the first.</summary>
    readonly SemaphoreSlim asking = new(1, 1);

    public IReadOnlyList<Paired> Paired
    {
        get
        {
            try { return model.Store.Raw(Key) is string s ? JsonSerializer.Deserialize<Paired[]>(s) ?? [] : []; }
            catch (JsonException) { return []; }
        }
    }

    void Save(IEnumerable<Paired> list)
    {
        model.Store.SetRaw(Key, JsonSerializer.Serialize(list.ToArray()));
        model.Notify();
    }

    /// <summary>Settings' Remove: the program gets nothing from now on, and pairs again to come back.</summary>
    public void Remove(string id)
    {
        unlocked.Remove(id);
        Save(Paired.Where(p => p.Id != id));
    }

    /// <summary>
    /// The 8 digits both sides show while pairing: the first 32 bits of the SHA-256 of the secret and then the app's
    /// nonce, as cli/src/app.rs makes them.
    /// </summary>
    public static string Code(string secret, string nonce)
    {
        var h = SHA256.HashData(Encoding.UTF8.GetBytes(secret + nonce));
        var n = ((uint)h[0] << 24 | (uint)h[1] << 16 | (uint)h[2] << 8 | h[3]) % 100_000_000;
        return $"{n / 10_000:D4} {n % 10_000:D4}";
    }

    static string Hash(string secret) => Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(secret)));

    static bool Hex(string? s, int bytes) => s?.Length == bytes * 2 && s.All(Uri.IsHexDigit);

    Paired? Find(string? id, string? secret)
    {
        if (!Hex(id, 16) || !Hex(secret, 32)) return null;
        var p = Paired.FirstOrDefault(p => p.Id == id);
        var hash = Encoding.ASCII.GetBytes(Hash(secret!));
        return p != null && CryptographicOperations.FixedTimeEquals(Encoding.ASCII.GetBytes(p.Hash), hash) ? p : null;
    }

    bool Open(Paired p) => !p.Cli && !model.Locked && unlocked.TryGetValue(p.Id, out var e) && e.Epoch == model.Epoch && e.P == p;

    /// <summary>
    /// A paired browser reads the vaults whenever the app is unlocked, once <see cref="Trust"/> finds its pairing signed
    /// (checked once each unlock). It used to need a prompt of its own after the app's unlock (Windows Hello again,
    /// right after the one that unlocked the app); but that guarded nothing the pairing doesn't: between that prompt
    /// and the app's next lock its secret alone was enough anyway (DESIGN "What it guarantees").
    /// </summary>
    async Task Admit(Paired p)
    {
        if (p.Cli || model.Locked || Open(p)) return;
        var epoch = model.Epoch;
        await Trust(p);
        Still(p);
        if (!model.Locked && model.Epoch == epoch) unlocked[p.Id] = (epoch, p);
    }

    /// <summary>This pairing's HMAC under <paramref name="account"/>'s Account Key.</summary>
    async Task<byte[]> Mac(string account, Paired p)
    {
        var u = await model.Call(c => c.UnlockData(account));
        try { return HMACSHA256.HashData(u.AccountKey, Encoding.UTF8.GetBytes($"plaintext paired program\0{p.Id}\0{p.Name}\0{p.Hash}\0{p.Added}\0{p.Cli}")); }
        finally { CryptographicOperations.ZeroMemory(u.AccountKey); }
    }

    static Dictionary<string, string> Sigs(Paired p) =>
        (p.Sig ?? "").Split(',', StringSplitOptions.RemoveEmptyEntries).Select(x => x.Split('=', 2)).Where(x => x.Length == 2).GroupBy(x => x[0]).ToDictionary(g => g.Key, g => g.First()[1]);

    /// <summary>
    /// The pairing as the app made it: signed under an open account. One that no signed-in account signed (written into
    /// <c>plaintext.json</c> by another program, or paired before pairings were signed) is removed, and pairs again.
    /// Once the app is unlocked for it: a window that came up for this stays up when it's refused.
    /// </summary>
    async Task Trust(Paired p)
    {
        try
        {
            var sigs = Sigs(p);
            foreach (var a in model.Accounts)
            {
                if (!sigs.TryGetValue(a.Id, out var sig) || !Hex(sig, 32)) continue;
                var mac = await Mac(a.Id, p);
                if (CryptographicOperations.FixedTimeEquals(Convert.FromHexString(sig), mac)) return;
            }
            if (model.Known.Any(k => sigs.ContainsKey(k.Id) && model.Account(k.Id) == null))
                throw new Refusal("locked", "Unlock all your accounts in Plaintext, then try again.");
            Remove(p.Id);
            throw new Refusal("unpaired", "This isn't paired with the Plaintext app. Pair it again.");
        }
        catch (Exception)
        {
            prompts.KeepShown();
            throw;
        }
    }

    /// <summary>The answer to one message, as the channel sends it back: <c>{"ok": …}</c> or <c>{"error": {name, message}}</c>.</summary>
    public async Task<JsonObject> Answer(JsonNode? msg)
    {
        try { return new JsonObject { ["ok"] = await Ask(msg) }; }
        catch (Refusal r) { return Error(r.Name, r.Message); }
        catch (PlaintextException e) { return Error(Name(e), e.Message); } // English, as everything sent: the extension translates it itself
    }

    public static JsonObject Error(string name, string message) => new() { ["error"] = new JsonObject { ["name"] = name, ["message"] = message } };

    static string Name(PlaintextException e) => e switch
    {
        PlaintextException.Locked => "locked",
        PlaintextException.Network => "network",
        PlaintextException.SignedOut => "signed_out",
        PlaintextException.NotFound => "not_found",
        _ => "refused",
    };

    sealed class Refusal(string name, string message) : Exception(message)
    {
        public string Name { get; } = name;
    }

    static string Str(JsonNode? msg, string key) => msg?[key] is JsonValue v && v.TryGetValue<string>(out var s) ? s : "";

    async Task<JsonNode?> Ask(JsonNode? msg)
    {
        var action = Str(msg, "action");
        var (id, secret) = (Str(msg?["client"], "id"), Str(msg?["client"], "secret"));
        switch (action)
        {
            case "pairStart": return await PairStart(Str(msg, "name"), id, secret, Str(msg, "kind") == "cli");
            case "pairWait":
                if (pending.TryGetValue(id, out var wait)) await wait;
                return Find(id, secret) != null ? true : throw new Refusal("refused", "Plaintext didn't pair with it.");
            // Clients from before pairStart, whose code came from their own secret alone: another program that saw the
            // code could make up a secret with the same one.
            case "pair": throw new Refusal("refused", "This version can't pair with the Plaintext app. Update it, then pair again.");
        }
        // Nothing, not even which accounts are here, for a program that isn't paired.
        var p = Find(id, secret) ?? throw new Refusal("unpaired", "This isn't paired with the Plaintext app. Pair it again.");
        switch (action)
        {
            case "status":
                // Signed by an account that's locked: locked to it, until that account unlocks too.
                try { await Admit(p); }
                catch (Refusal r) when (r.Name == "locked") { }
                return Status(p);
            // A browser's secret sits in its profile: it never gets a session, and the CLI never reads items.
            case "unlock" when !p.Cli: return await Unlock(p);
            // The popup's Lock: a browser is unlocked whenever the app is, so locking it locks the app. (The CLI keeps
            // the session it was lent, and forgets it on its own.)
            case "lock":
                if (!p.Cli && !model.Locked) model.Lock();
                return true;
            case "unpair": Remove(p.Id); return true;
            // The popup's Open Plaintext: the window comes forward and stays, as the person asked for it.
            case "open": prompts.ShowUnlock(); prompts.KeepShown(); return true;
            case "session" when p.Cli: return await Session(p, Str(msg, "server"), Str(msg, "username"));
            case "generate":
                {
                    var pw = Ffi.GeneratePassword(PopupRecipe(msg?["recipe"]));
                    return new JsonObject { ["password"] = pw, ["bits"] = Ffi.PasswordStrength(pw).Bits };
                }
            case "totp": return Ffi.TotpCode(Str(msg, "spec")) is { } t ? new JsonArray(t.Code, t.Remaining, t.Next) : null;
            // The browser copies and clears what it copied after this time: another app's clipboard isn't the app's to clear.
            case "copied": return new JsonObject { ["count"] = 0, ["seconds"] = model.Store.ClipboardSeconds };
            case "clearClipboard": return false;
            // Every sign-in and every new passkey asks the person, naming the browser and the site.
            case "passkeyGet" when !p.Cli: return await Passkey(p, msg!, false);
            case "passkeyCreate" when !p.Cli: return await Passkey(p, msg!, true);
            case "passkeyCancel" when !p.Cli: PasskeyCancel(Str(msg, "request")); return true;
            // Whether the page should offer passkeys.
            case "passkeyAvailable" when !p.Cli: return prompts.AnswersPasskeys && !model.Locked;
        }
        // Everything below reads the vaults. None of it counts as activity: a program could otherwise keep the app
        // from locking itself.
        if (p.Cli) throw new Refusal("refused", "Do this in the Plaintext app.");
        await Admit(p);
        if (!Open(p)) throw new Refusal("locked", "Unlock Plaintext first.");
        var (account, vault, item) = (Str(msg, "key"), Str(msg, "vault"), Str(msg, "id"));
        switch (action)
        {
            case "list": return await List(msg?["page"] is JsonValue pv && pv.TryGetValue<string>(out var at) ? at : null, Str(msg, "query"));
            case "item":
                {
                    var d = await model.Call(c => c.Item(account, vault, item));
                    return new JsonObject
                    {
                        ["title"] = d.Title, ["kind"] = d.Kind, ["username"] = d.Username, ["password"] = d.Password, ["totp"] = d.Totp,
                        ["urls"] = new JsonArray([.. d.Urls.Select(u => (JsonNode?)u)]), ["notes"] = d.Notes, ["conceal_notes"] = d.ConcealNotes,
                        ["sections"] = new JsonArray([.. Ffi.ShownSections(d.Kind, d.Sections).Select(s => (JsonNode?)new JsonObject
                        {
                            ["title"] = s.Title,
                            ["fields"] = new JsonArray([.. s.Fields.Select(f => (JsonNode?)new JsonObject { ["label"] = f.Label, ["value"] = f.Value, ["type"] = f.Kind })]),
                        })]),
                    };
                }
            case "fill":
                {
                    var page = Str(msg, "page");
                    var f = await model.Call(c => c.FillLogin(account, vault, item, page));
                    return new JsonObject { ["username"] = f.Username, ["password"] = f.Password };
                }
            // What the popup's generator made and the person used: the app keeps the history (DESIGN "Generated values").
            case "generated":
                {
                    var (value, page) = (Str(msg, "value"), Str(msg, "page"));
                    var username = msg?["username"] is JsonValue uv && uv.TryGetValue<bool>(out var un) && un;
                    await model.Call(c => { c.RecordGenerated(value, username, page); return true; });
                    return true;
                }
            // The Identity items' usernames and addresses, for a new account's username.
            case "ownNames":
                return new JsonArray([.. (await model.Call(c => c.OwnNames())).Select(n => (JsonNode?)new JsonObject { ["value"] = n.Value, ["title"] = n.Title })]);
            // A login submitted (or a generated password filled) in the browser: what to offer, then saving it once
            // the person says so in the popup.
            case "saveOffer":
                {
                    var (page, username, password) = (Str(msg, "page"), Str(msg, "username"), Str(msg, "password"));
                    var o = await model.Call(c => c.SaveOffer(page, username, password));
                    return o is null ? null : new JsonObject { ["key"] = o.Account, ["offer"] = o.Offer, ["username"] = o.Username, ["vault"] = o.Vault };
                }
            case "saveLogin":
                {
                    var (page, username, password) = (Str(msg, "page"), Str(msg, "username"), Str(msg, "password"));
                    await model.Call(c => c.SaveLogin(account, page, username, password));
                    return true;
                }
            // The popup's New login: where it can go, then the login. Only these fields, and the app makes the id, so it
            // never changes an existing item.
            case "vaults":
                return new JsonArray([.. model.Vaults.Where(v => model.Account(v.AccountId) != null && v.Role is Role.Writer or Role.Owner).Select(v => (JsonNode?)new JsonObject
                {
                    ["key"] = v.AccountId, ["account"] = model.KnownAccount(v.AccountId)?.Name, ["id"] = v.Id, ["name"] = v.Name, ["default"] = v.IsDefault,
                })]);
            case "addLogin":
                {
                    var url = Str(msg, "url");
                    var data = Ffi.ItemTemplate("login") with
                    {
                        Title = Str(msg, "title"), Username = Str(msg, "username"), Password = Str(msg, "password"), Urls = url.Length == 0 ? [] : [url],
                        Notes = Str(msg, "notes"), ExactHost = msg?["exact"] is JsonValue e && e.TryGetValue<bool>(out var exact) ? exact : model.Store.NewExact,
                    };
                    return new JsonObject { ["id"] = await model.Call(c => c.PutItem(account, vault, null, data)) };
                }
        }
        throw new Refusal("refused", "Do this in the Plaintext app.");
    }

    /// <summary>
    /// Ask the person whether to pair, showing a code made with a nonce the app picks only now that the program's secret
    /// is here (DESIGN "Pairing"); answers with the nonce, so the program can show the code too, while the prompt stays
    /// up. The app unlocks first: the pairing is signed under the open accounts (<see cref="Paired.Sig"/>).
    /// </summary>
    async Task<JsonNode?> PairStart(string name, string id, string secret, bool cli)
    {
        if (!Hex(id, 16) || !Hex(secret, 32)) throw new Refusal("refused", "That pairing request is malformed.");
        // Shown in the app's prompts: one short line of printable text. A CLI pairing gets sessions, so it can't
        // call itself "Chrome" in them.
        name = cli ? "Plaintext CLI" : new string([.. name.Where(c => !char.IsControl(c))]).Trim();
        name = name.Length == 0 ? "A program on this PC" : name.Length > 40 ? name[..40] : name;
        var epoch = await Unlocked();
        try { await Turn(); }
        catch (Exception)
        {
            prompts.KeepShown();
            throw;
        }
        if (model.Locked || model.Epoch != epoch)
        {
            asking.Release();
            prompts.KeepShown();
            throw new Refusal("locked", "Plaintext locked meanwhile. Try again.");
        }
        // Signed before the prompt: the window going back to the notification area after it may lock the app (Auto-lock:
        // Immediately), which would leave nothing to sign with once the person chose Pair.
        var p = new Paired(id, name, Hash(secret), DateTimeOffset.UtcNow.ToUnixTimeSeconds(), cli);
        var sigs = new List<string>();
        try
        {
            foreach (var a in model.Accounts) sigs.Add($"{a.Id}={Convert.ToHexStringLower(await Mac(a.Id, p))}");
            if (model.Locked || model.Epoch != epoch) throw new Refusal("locked", "Plaintext locked meanwhile. Try again.");
            if (sigs.Count == 0) throw new Refusal("locked", "Unlock an account in Plaintext, then try again.");
        }
        catch (Exception)
        {
            asking.Release();
            prompts.KeepShown();
            throw;
        }
        p = p with { Sig = string.Join(',', sigs) };
        var nonce = Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(16));
        var answered = new TaskCompletionSource();
        pending[id] = answered.Task;
        _ = Ask();
        return new JsonObject { ["nonce"] = nonce };

        async Task Ask()
        {
            try
            {
                if (!await prompts.Pair(name, Code(secret, nonce))) return;
                // A new pairing under an old id starts locked: whoever holds it now hasn't unlocked yet.
                unlocked.Remove(id);
                Save(Paired.Where(x => x.Id != id).Append(p));
            }
            catch (Exception) { /* not paired: pairWait says so */ }
            finally
            {
                asking.Release();
                if (pending.TryGetValue(id, out var t) && t == answered.Task) pending.Remove(id);
                answered.SetResult();
            }
        }
    }

    JsonObject Status(Paired p)
    {
        var open = Open(p);
        return new JsonObject
        {
            ["native"] = true,
            ["accounts"] = new JsonArray([.. model.Known.Select(k => (JsonNode?)new JsonObject
            {
                ["key"] = k.Id, ["server"] = k.Server, ["username"] = k.Username, ["unlocked"] = open && model.Account(k.Id) != null,
            })]),
            ["unlock"] = "Unlock with Plaintext",
            // For the extension to say when the two are different versions and the app doesn't answer.
            ["version"] = Upgrade.Version,
            // This app adds logins, and makes passphrases and usernames (whose history it keeps) for the popup (an older
            // one doesn't). `newExact`: how its New login starts "Fill only on this subdomain".
            ["newLogin"] = true, ["newExact"] = model.Store.NewExact, ["words"] = true, ["usernames"] = true,
            // The extension answers pages' passkey calls through this app. Elsewhere on Windows the system does, or nobody.
            // `passkeyFrames`: it takes `top`, the page around a frame of another site that asks, and names both.
            ["passkeys"] = prompts.AnswersPasskeys, ["passkeyFrames"] = true,
        };
    }

    /// <summary>The popup's generator recipe: characters, words (<c>type: "memorable"</c>) or a username, within what the app's own generator offers.</summary>
    internal static Recipe PopupRecipe(JsonNode? r)
    {
        bool Flag(string k, bool or) => r?[k] is JsonValue v && v.TryGetValue<bool>(out var b) ? b : or;
        int Num(string k, int or) => r?[k] is JsonValue v && v.TryGetValue<int>(out var n) ? n : or;
        var type = r?["type"] is JsonValue t && t.TryGetValue<string>(out var k) ? k : "";
        if (type == "username") return new Recipe.Username();
        if (type == "memorable")
        {
            var sep = r?["separator"] is JsonValue sv && sv.TryGetValue<string>(out var s) && s is "-" or "." or "_" or " " or "," ? s : "-";
            return new Recipe.Memorable((uint)Math.Clamp(Num("words", 4), 3, 10), sep, Flag("capitalize", false), Flag("number", false));
        }
        return new Recipe.Random((uint)Math.Clamp(Num("length", 20), 8, 64), Flag("digits", true), Flag("symbols", true));
    }

    /// <summary>The app unlocked, after asking for the window if it's locked; the epoch it's unlocked in. <paramref name="opened"/>
    /// runs as soon as the person unlocked it. The sync that follows isn't waited for: what this PC has fills right away, and
    /// a server that's slow or away would hold up the browser.</summary>
    async Task<int> Unlocked(Action? opened = null)
    {
        var wasLocked = model.Locked;
        if (wasLocked) prompts.ShowUnlock();
        var until = DateTime.UtcNow + Wait;
        while (model.Locked && DateTime.UtcNow < until) await Task.Delay(100);
        if (wasLocked && !model.Locked) opened?.Invoke();
        if (model.Locked)
        {
            prompts.KeepShown();
            throw new Refusal("locked", "Unlock Plaintext in its window, then try again.");
        }
        return model.Epoch;
    }

    /// <summary>Wait for any other prompt to close, up to <see cref="Wait"/>.</summary>
    async Task Turn()
    {
        if (!await asking.WaitAsync(Wait)) throw new Refusal("refused", "Plaintext is asking about something else. Answer it there, then try again.");
    }

    /// <summary>Ask something of its own (a new passkey's prompt) in its turn: until it's done, no other request brings a
    /// prompt up or takes the window down.</summary>
    public async Task<T> InTurn<T>(Func<Task<T>> ask)
    {
        await Turn();
        try { return await ask(); }
        finally { asking.Release(); }
    }

    /// <summary>Ask the person, unless <paramref name="done"/> already holds once it's this question's turn; then check the app hasn't locked meanwhile.</summary>
    async Task Allowed(string message, int epoch, Func<bool>? done = null)
    {
        await Turn();
        var asked = false;
        try
        {
            if (model.Locked || model.Epoch != epoch) throw new Refusal("locked", "Plaintext locked meanwhile. Try again.");
            if (done?.Invoke() != true)
            {
                asked = true;
                if (!await prompts.Allow(message)) throw new Refusal("refused", "Plaintext didn't allow it.");
            }
        }
        finally
        {
            // No prompt took the window back down: a window that came up for this stays up for the person.
            if (!asked) prompts.KeepShown();
            asking.Release();
        }
        if (model.Locked || model.Epoch != epoch) throw new Refusal("locked", "Plaintext locked meanwhile. Try again.");
    }

    // ----- The SSH agent's questions (Ssh.cs) -----

    /// <summary>Plaintext unlocked: right away when it is, else once the person unlocked it in its window.</summary>
    public async Task<bool> SshUnlock()
    {
        if (!model.Locked) return true;
        // Signed out of every account: nothing to unlock, and nothing to offer.
        if (model.Known.Count == 0) return false;
        try { await Unlocked(); }
        catch (Refusal) { return false; }
        // The signature it was unlocked for asks next, and "Immediately" locks Plaintext as it leaves.
        _ = Leave(1500);
        return true;
    }

    public async Task<bool> SshAllow(SshAsk ask)
    {
        var epoch = model.Epoch;
        if (model.Locked || !await asking.WaitAsync(Wait)) return false;
        try { return !model.Locked && model.Epoch == epoch && await prompts.Ask(SshService.Question(ask), SshService.Detail(ask)) && !model.Locked && model.Epoch == epoch; }
        finally
        {
            asking.Release();
            _ = Leave(500); // once it's signed
        }
    }

    /// <summary>The window goes back, unless something else asks by then.</summary>
    async Task Leave(int ms)
    {
        await Task.Delay(ms);
        if (asking.CurrentCount > 0) prompts.Done();
    }

    async Task<JsonNode?> Unlock(Paired p)
    {
        // The app locks whenever another window comes to the front, the browser's included: nothing could ever fill.
        if (model.Store.AutoLockMinutes == 0)
            throw new Refusal("refused", $"Plaintext locks as soon as you switch apps, so {p.Name} can't fill from it. In Plaintext's Settings, set Auto-lock to a time instead of Immediately.");
        // With the app locked, its window comes up and the person unlocks it there, which unlocks the browser too; then
        // it steps aside, so they're back in the browser.
        if (!Open(p))
        {
            await Unlocked(() =>
            {
                if (asking.CurrentCount == 0) return; // a passkey waits for the same unlock, and asks in the window next
                if (model.Store.StepAside) prompts.StepAside(); else prompts.KeepShown();
            });
            await Admit(p);
            if (!Open(p)) throw new Refusal("locked", "Plaintext locked meanwhile. Try again.");
        }
        return new JsonArray([.. model.Accounts.Select(a => (JsonNode?)new JsonObject { ["key"] = a.Id, ["ok"] = true })]);
    }

    /// <summary>The app's own session of one open account (token and Account Key), after a prompt every time.</summary>
    async Task<JsonNode?> Session(Paired p, string server, string username)
    {
        static string Norm(string s) => s.Trim().TrimEnd('/').ToLowerInvariant();
        KnownAccount? Match() => model.Known.FirstOrDefault(k => Norm(k.Server) == Norm(server) && k.Username == username);
        if (Match() == null) throw new Refusal("not_found", $"The Plaintext app isn't signed in to {username} on {Text.Host(server)}.");
        // Without Windows Hello's stored sessions every lock ends the app's sessions, and with "Immediately" it locks
        // as soon as the terminal comes to the front.
        if (model.Store.AutoLockMinutes == 0 && !model.KeepsSessions)
            throw new Refusal("refused", "Plaintext ends its session as soon as you switch apps (Auto-lock: Immediately, without Windows Hello), so it can't lend it to the CLI.");
        var wasLocked = model.Locked;
        var epoch = await Unlocked();
        // Unlocked here: the sync that started finds a session the server has ended, which Windows Hello opens from this
        // PC's copies all the same, and the CLI would be lent.
        var until = DateTime.UtcNow + Wait;
        while (wasLocked && !model.Locked && model.Syncing && DateTime.UtcNow < until) await Task.Delay(100);
        if (Match() is not { } k || model.Account(k.Id) == null)
        {
            prompts.KeepShown();
            throw new Refusal("locked", $"{username} on {Text.Host(server)} is locked in Plaintext. Unlock it there, then try again.");
        }
        await Trust(p);
        // Taken before the prompt: the window going back to the notification area after it may lock the app (Auto-lock:
        // Immediately), which would refuse this. It's handed over only once allowed in this same epoch, and wiped as
        // soon as the app locks while the prompt is up.
        UnlockData u;
        try { u = await model.Call(c => c.UnlockData(k.Id)); }
        catch (Exception)
        {
            prompts.KeepShown();
            throw;
        }
        void Wipe()
        {
            if (model.Locked || model.Epoch != epoch) CryptographicOperations.ZeroMemory(u.AccountKey);
        }
        model.Changed += Wipe;
        try
        {
            await Allowed(Lf("Let {name} unlock {account}? It stays unlocked there for 12 hours.", ("name", p.Name), ("account", k.Name)), epoch);
            Still(p);
            return new JsonObject
            {
                ["token"] = u.Token,
                ["account_id"] = Convert.ToHexStringLower(u.AccountId),
                ["account_key"] = Convert.ToHexStringLower(u.AccountKey),
            };
        }
        finally
        {
            model.Changed -= Wipe;
            CryptographicOperations.ZeroMemory(u.AccountKey);
        }
    }

    /// <summary>Still paired as it was when it asked: not removed, nor paired again under its id, while its prompt was up.</summary>
    void Still(Paired p)
    {
        if (!Paired.Contains(p)) throw new Refusal("unpaired", "This isn't paired with the Plaintext app. Pair it again.");
    }

    /// <summary>The page's logins first, then the items with a passkey for its site, then everything matching the search, as many as fit in one message.</summary>
    async Task<JsonNode> List(string? page, string query)
    {
        var names = model.Known.ToDictionary(k => k.Id, k => k.Name);
        var (all, here, keys) = await model.Call(c => (c.Items(null, null, query, false), page == null ? [] : c.LoginsFor(page), page == null ? [] : c.PasskeysOn(page)));
        var mine = here.Select(s => (s.AccountId, s.VaultId, s.Id)).ToHashSet();
        var passkeys = keys.ToLookup(k => (k.AccountId, k.VaultId, k.ItemId));
        var rows = all.Select(s => (Here: mine.Contains((s.AccountId, s.VaultId, s.Id)), S: s)).OrderBy(r => r.Here ? 0 : passkeys.Contains((r.S.AccountId, r.S.VaultId, r.S.Id)) ? 1 : 2);
        var list = new JsonArray();
        var size = 1024;
        foreach (var (isHere, s) in rows)
        {
            var row = new JsonObject
            {
                ["account"] = s.AccountId, ["account_name"] = names.GetValueOrDefault(s.AccountId, ""), ["vault"] = s.VaultId, ["id"] = s.Id,
                ["vault_name"] = s.VaultName, ["kind"] = s.Kind, ["title"] = s.Title, ["username"] = s.Subtitle, ["favorite"] = s.Favorite,
                ["here"] = isHere, ["has_password"] = s.HasPassword, ["has_totp"] = s.HasTotp, ["sign_in"] = s.SignIn, ["writable"] = false,
                ["brand"] = s.Brand,
                ["passkeys"] = new JsonArray([.. passkeys[(s.AccountId, s.VaultId, s.Id)].Select(k => (JsonNode?)new JsonObject { ["credential"] = Base64Url.EncodeToString(k.CredentialId), ["user"] = k.UserName, ["rp"] = k.RpId })]),
            };
            size += Encoding.UTF8.GetByteCount(row.ToJsonString()) + 1;
            if (size >= MaxReply) break;
            list.Add(row);
        }
        return new JsonObject { ["rows"] = list, ["several"] = model.Accounts.Length > 1 };
    }
}
