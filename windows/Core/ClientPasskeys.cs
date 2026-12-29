using System.Buffers.Text;
using System.Security.Cryptography;
using System.Text.Json.Nodes;
using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>
/// A paired browser's passkeys, where Windows can't call Plaintext for them (<see cref="IClientPrompts.AnswersPasskeys"/>):
/// the extension wraps the page's <c>navigator.credentials</c> and asks here, as with the Linux app (DESIGN "Passkeys in
/// the browser"); the keys never leave the app. Until a prompt has shown, an error lets the browser's own prompt answer
/// instead (nothing here for the site, a site Plaintext can't serve). From then on the browser would refuse the page
/// anyway, so every error is <c>not_allowed</c>, except when the person asks for the browser's prompt there.
/// </summary>
internal sealed partial class Clients
{
    /// <summary>The request being asked about: one at a time, as a browser allows.</summary>
    (string Id, CancellationTokenSource Cancel)? passkey;
    /// <summary>Requests the page gave up on before they were asked: the two travel on their own connections and can cross.</summary>
    readonly Queue<string> gone = new();

    static Refusal Malformed() => new("refused", "That passkey request is malformed.");
    static Refusal Stopped() => new("not_allowed", "The page stopped asking.");
    static Refusal Locked() => new("locked", "Plaintext is locked.");

    /// <summary>The page gave up on <paramref name="request"/>: its prompt closes, and nothing is saved unless the person already allowed it.</summary>
    void PasskeyCancel(string request)
    {
        if (request.Length is 0 or > 64) return;
        if (passkey is { } now && now.Id == request) { now.Cancel.Cancel(); return; }
        gone.Enqueue(request);
        if (gone.Count > 16) gone.Dequeue();
    }

    /// <summary>Sign in with a passkey, or make one (<paramref name="create"/>).</summary>
    async Task<JsonNode?> Passkey(Paired p, JsonNode msg, bool create)
    {
        if (!prompts.AnswersPasskeys) throw new Refusal("passkeys_off", "Plaintext doesn't answer passkeys here.");
        // The site is checked as the browser would, against the page's address as the browser reported it.
        var party = Ffi.WebauthnRelyingParty(create ? Str(msg["rp"], "id") : Str(msg, "rpId"), Str(msg, "page")) ?? throw new Refusal("refused", "This page can't use passkeys for that site.");
        // A frame in another site's page (`top`, as the browser reported it): the prompt names both.
        var framed = msg["top"] == null ? null : Ffi.WebauthnFramed(Str(msg, "page"), Str(msg, "top")) ?? throw new Refusal("refused", "This page can't use passkeys for that site.");
        string Detail(string s) => framed == null ? s : $"{s}\n\n{Lf("{site} is asking from inside a page on {top}.", ("site", framed.Site), ("top", framed.Top))}";
        var json = Options(msg, party.RpId, create);
        var r = Ffi.WebauthnRequest(json) ?? throw Malformed();
        if (create && !r.Supported) throw new Refusal("none", "Plaintext can't make the kind of passkey this site asks for.");

        var picked = false; // the person picked this very passkey in the extension's list on the page
        async Task<List<PasskeyInfo>> Find()
        {
            await Admit(p);
            if (!Open(p)) throw Locked();
            var all = await model.Call(c => c.PasskeysFor(r.RpId));
            // For a new passkey: the ones the site has already.
            List<PasskeyInfo> fit = [.. all.Where(k => (!create && r.Credentials.Length == 0) || r.Credentials.Any(x => x.AsSpan().SequenceEqual(k.CredentialId)))];
            var pick = create ? null : msg["pick"];
            var one = pick == null ? null : fit.Find(k => k.AccountId == Str(pick, "account") && k.VaultId == Str(pick, "vault") && k.ItemId == Str(pick, "id") && Base64Url.EncodeToString(k.CredentialId) == Str(pick, "credential"));
            picked = one != null;
            return one == null ? fit : [one];
        }

        var found = new List<PasskeyInfo>();
        // Sites also ask as they load, so only a click on the page brings a locked window up.
        var wasLocked = model.Locked;
        if (wasLocked) { if (msg["active"] is not JsonValue v || !v.TryGetValue<bool>(out var active) || !active) throw Locked(); }
        else
        {
            found = await Find();
            if (!create && found.Count == 0) throw new Refusal("none", "Plaintext has no passkey for this site.");
        }

        // A retry can arrive before its first try's cancel: that one's prompt is closing.
        var request = Str(msg, "request");
        for (var i = 0; i < 20 && passkey != null; i++) await Task.Delay(50);
        if (passkey != null || asking.CurrentCount == 0) throw new Refusal("not_allowed", "Plaintext is asking about something else. Answer it there, then try again.");
        if (request.Length == 0 || gone.Contains(request)) throw Stopped();
        using var cancel = new CancellationTokenSource(Wait);
        var ct = cancel.Token;
        passkey = (request, cancel);
        var prompted = false;
        var instead = false; // the person wants the browser's own prompt
        var opened = false; // the person unlocked it for this, and the pairing holds
        try
        {
            return await InTurn(async () =>
            {
                if (wasLocked)
                {
                    await UnlockedInSight(ct);
                    found = await Find();
                    opened = true;
                    // This PC's copies may be behind: another device's passkey for the site, or its login for a new one.
                    if (create || found.Count == 0)
                    {
                        await model.Synced(ct);
                        found = await Find();
                    }
                    if (!create && found.Count == 0) throw new Refusal("none", "Plaintext has no passkey for this site.");
                    cancel.CancelAfter(Wait);
                }
                ct.ThrowIfCancellationRequested();
                var epoch = model.Epoch;
                // Checked before and after everything the person or the core takes time for.
                void Allowed(bool yes)
                {
                    if (model.Locked || model.Epoch != epoch) throw new Refusal("locked", "Plaintext locked meanwhile. Try again.");
                    ct.ThrowIfCancellationRequested();
                    Still(p);
                    if (!yes) throw new Refusal("not_allowed", "Plaintext didn't allow it.");
                }
                Allowed(true);
                // Where the browser vouches that nothing covered the list it was picked in (Firefox can't).
                if (picked && framed == null && msg["pick"]?["seen"] is JsonValue v && v.TryGetValue(out bool seen) && seen && model.Store.TrustsPickedPasskeys) return await Sign(found[0]);
                prompted = true;
                (string, string) site = ("site", r.RpId), user = ("user", r.UserName), name = ("name", p.Name);
                if (!create)
                {
                    var one = found.Count == 1 ? found[0] : null;
                    var pick = await prompts.PickPasskey(
                        one == null ? Lf("Sign in to {site}?", site) : Lf("Sign in to {site} as {user}?", site, ("user", one.UserName.Length > 0 ? one.UserName : one.Title)),
                        Detail(Lf("{name} asks to sign in with a passkey from Plaintext.", name)), found, !wasLocked, ct);
                    Allowed(pick >= 0 && pick < found.Count);
                    return await Sign(found[pick]);
                }
                if (found.Count > 0)
                {
                    // The site learns Plaintext holds one only after the person saw it (WebAuthn asks for that consent).
                    Allowed(await prompts.PasskeyExists(
                        r.UserName.Length > 0 ? Lf("Plaintext already has a passkey for {user} on {site}", user, site) : Lf("Plaintext already has a passkey for {site}", site),
                        Detail(Lf("{name} asked to make another one. Sign in with the one you have.", name)), ct));
                    throw new Refusal("exists", "Plaintext already has a passkey for this account on this site.");
                }
                var place = await prompts.PlacePasskey(r, Detail(Lf("{name} asks to make a passkey. Plaintext keeps it with your logins.", name)), !wasLocked, ct);
                Allowed(place != null);
                var made = await model.Call(c => c.PasskeyRegister(place!, r.RpId, r.RpName, r.UserName, r.UserHandle, Ffi.WebauthnPrfSalts(json, [])));
                model.Reload();
                // Saved, and nothing secret goes out but the PRF output the person just allowed: answered even if the app
                // locked meanwhile, or the site would never hear of its passkey.
                return Flat(Ffi.WebauthnRegistrationJson(made, Ffi.WebauthnClientData("webauthn.create", r.Challenge, party.Origin, framed?.Origin), json) ?? throw new Refusal("refused", "Plaintext couldn't make a passkey."));

                async Task<JsonNode?> Sign(PasskeyInfo k)
                {
                    var data = Ffi.WebauthnClientData("webauthn.get", r.Challenge, party.Origin, framed?.Origin);
                    var signed = await model.Call(c => c.PasskeyAssert(k.AccountId, k.VaultId, k.ItemId, k.RpId, k.CredentialId, SHA256.HashData(data), Ffi.WebauthnPrfSalts(json, k.CredentialId)));
                    Allowed(true); // locked or removed while it signed: nothing goes out
                    return Flat(Ffi.WebauthnAssertionJson(k.CredentialId, signed, data));
                }
            });
        }
        catch (OperationCanceledException) { throw Stopped(); }
        catch (BrowserInstead)
        {
            instead = true;
            throw new Refusal("none", "The browser asks instead.");
        }
        catch (Refusal e) when (prompted && e.Name is not ("unpaired" or "exists")) { throw new Refusal("not_allowed", e.Message); }
        catch (PlaintextException e) when (prompted)
        {
            // The page only hears no, so Plaintext says why.
            if (e is not PlaintextException.Locked)
                prompts.Notify(create ? Lf("The passkey for {site} wasn't saved. {error}", ("site", r.RpId), ("error", Text.Error(e))) : Lf("The passkey for {site} didn't work. {error}", ("site", r.RpId), ("error", Text.Error(e))));
            throw new Refusal("not_allowed", e.Message);
        }
        finally
        {
            passkey = null;
            // Still locked: the person may be typing the password, which mustn't end up in the page.
            if (wasLocked && (!opened || model.Locked)) prompts.KeepShown();
            else if (wasLocked && model.Store.StepAside) prompts.StepAside();
            else if (wasLocked || prompted) prompts.Done();
            if (instead) await prompts.OutOfFront();
        }
    }

    /// <summary>The window comes up to be unlocked. Closed or minimized instead, the browser's own prompt answers.</summary>
    async Task UnlockedInSight(CancellationToken ct)
    {
        prompts.ShowUnlock();
        var seen = false;
        while (model.Locked)
        {
            if (prompts.InSight) seen = true;
            else if (seen) throw Locked();
            if (ct.IsCancellationRequested) throw Locked();
            await Task.Delay(100, CancellationToken.None);
        }
    }

    /// <summary>The extension's request (extension/background.js <c>passkey</c>) as WebAuthn's own options JSON, which the core reads.</summary>
    static string Options(JsonNode msg, string rpId, bool create)
    {
        // A list that isn't one fails it all: without it, any passkey for the site would do.
        JsonArray Each(string key, string name) => msg[key] switch
        {
            null => [],
            JsonArray a => new JsonArray([.. a.Select(x => (JsonNode?)new JsonObject { [name] = x?.DeepClone() })]),
            _ => throw Malformed(),
        };
        var o = new JsonObject { ["challenge"] = msg["challenge"]?.DeepClone(), ["extensions"] = new JsonObject { ["prf"] = msg["prf"]?.DeepClone() } };
        if (!create)
        {
            o["rpId"] = rpId;
            o["allowCredentials"] = Each("allow", "id");
            return o.ToJsonString();
        }
        o["rp"] = new JsonObject { ["id"] = rpId, ["name"] = Str(msg["rp"], "name") };
        o["user"] = msg["user"]?.DeepClone();
        o["pubKeyCredParams"] = Each("algs", "alg");
        o["excludeCredentials"] = Each("exclude", "id");
        o["authenticatorSelection"] = new JsonObject { ["authenticatorAttachment"] = msg["attachment"]?.DeepClone() };
        return o.ToJsonString();
    }

    /// <summary>A <c>PublicKeyCredential</c>'s JSON as extension/passkeys.js builds the page's object from.</summary>
    static JsonObject Flat(string credential)
    {
        var c = JsonNode.Parse(credential)!;
        var o = c["response"]!.DeepClone().AsObject();
        o["credentialId"] = c["id"]!.GetValue<string>();
        if (c["clientExtensionResults"]?["prf"] is { } prf) o["prf"] = prf.DeepClone();
        return o;
    }
}
