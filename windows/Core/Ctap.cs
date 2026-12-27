using System.Formats.Cbor;

namespace Plaintext;

/// <summary>
/// The CTAP2 messages Windows hands a passkey provider (authenticatorMakeCredential and authenticatorGetAssertion, as
/// CBOR) and the replies it takes back. Only what Plaintext's passkeys do: ES256, and the prf extension, which Windows
/// passes on with its salts hashed already and takes the results of as an unsigned extension output.
/// </summary>
internal static class Ctap
{
    public sealed record MakeCredential(byte[] ClientDataHash, string RpId, string RpName, byte[] UserId, string UserName, bool Es256, List<byte[]> Exclude);
    public sealed record GetAssertion(string RpId, byte[] ClientDataHash, List<byte[]> Allow, Prf Prf);

    /// <summary>The salts a site wants PRF outputs for: a passkey's own entry (by credential id, in hex), else Any.</summary>
    public sealed record Prf(byte[][] Any, Dictionary<string, byte[][]> Each)
    {
        public byte[][] Salts(byte[] credentialId) => Each.TryGetValue(Convert.ToHexString(credentialId), out var own) ? own : Any;
    }

    /// <summary>authenticatorGetInfo: CTAP 2.0/2.1, a discoverable, user-verifying, internal authenticator for ES256.</summary>
    public static byte[] Info(Guid aaguid, bool prf)
    {
        var w = new CborWriter(CborConformanceMode.Ctap2Canonical);
        w.WriteStartMap(prf ? 6 : 5);
        w.WriteInt32(1);
        w.WriteStartArray(2); w.WriteTextString("FIDO_2_0"); w.WriteTextString("FIDO_2_1"); w.WriteEndArray();
        if (prf) { w.WriteInt32(2); w.WriteStartArray(1); w.WriteTextString("prf"); w.WriteEndArray(); }
        w.WriteInt32(3);
        w.WriteByteString(aaguid.ToByteArray(bigEndian: true));
        w.WriteInt32(4);
        w.WriteStartMap(3);
        w.WriteTextString("rk"); w.WriteBoolean(true);
        w.WriteTextString("up"); w.WriteBoolean(true);
        w.WriteTextString("uv"); w.WriteBoolean(true);
        w.WriteEndMap();
        w.WriteInt32(9);
        w.WriteStartArray(1); w.WriteTextString("internal"); w.WriteEndArray();
        w.WriteInt32(10);
        w.WriteStartArray(1);
        w.WriteStartMap(2); w.WriteTextString("alg"); w.WriteInt32(-7); w.WriteTextString("type"); w.WriteTextString("public-key"); w.WriteEndMap();
        w.WriteEndArray();
        w.WriteEndMap();
        return w.Encode();
    }

    /// <summary>A name in the site's own words: nothing that reorders or breaks the line of a prompt it's shown in.</summary>
    static string Plain(string s) => System.Text.RegularExpressions.Regex.Replace(s, @"[\p{Cc}\p{Cf}\u2028\u2029]", "");

    public static MakeCredential ParseMakeCredential(byte[] cbor)
    {
        byte[]? hash = null, userId = null;
        string? rpId = null;
        string rpName = "", userName = "";
        var es256 = false;
        var exclude = new List<byte[]>();
        var r = new CborReader(cbor, CborConformanceMode.Lax);
        ReadIntMap(r, key =>
        {
            switch (key)
            {
                case 1: hash = r.ReadByteString(); break;
                case 2: ReadTextMap(r, k => { if (k == "id") rpId = r.ReadTextString(); else if (k == "name") rpName = Plain(r.ReadTextString()); else r.SkipValue(); }); break;
                case 3: ReadTextMap(r, k => { if (k == "id") userId = r.ReadByteString(); else if (k == "name") userName = Plain(r.ReadTextString()); else r.SkipValue(); }); break;
                case 4:
                    ReadArray(r, () =>
                    {
                        long? alg = null;
                        string? type = null;
                        ReadTextMap(r, k => { if (k == "alg") alg = r.ReadInt64(); else if (k == "type") type = r.ReadTextString(); else r.SkipValue(); });
                        es256 |= alg == -7 && type == "public-key";
                    });
                    break;
                case 5: exclude = ReadCredentials(r); break;
                default: r.SkipValue(); break;
            }
        });
        if (hash == null || rpId == null || userId == null) throw new CborContentException("authenticatorMakeCredential without its clientDataHash, rp or user");
        return new MakeCredential(hash, rpId, rpName, userId, userName, es256, exclude);
    }

    public static GetAssertion ParseGetAssertion(byte[] cbor)
    {
        string? rpId = null;
        byte[]? hash = null;
        var allow = new List<byte[]>();
        var prf = new Prf([], []);
        var r = new CborReader(cbor, CborConformanceMode.Lax);
        ReadIntMap(r, key =>
        {
            switch (key)
            {
                case 1: rpId = r.ReadTextString(); break;
                case 2: hash = r.ReadByteString(); break;
                case 3: allow = ReadCredentials(r); break;
                case 4: prf = ReadPrf(r.ReadEncodedValue().ToArray()); break;
                default: r.SkipValue(); break;
            }
        });
        if (hash == null || rpId == null) throw new CborContentException("authenticatorGetAssertion without its rpId or clientDataHash");
        return new GetAssertion(rpId, hash, allow, prf);
    }

    /// <summary>The extensions' prf: {"prf": {"eval": {"first": salt, "second"?: salt}, "evalByCredential": {id: …}}}. One that
    /// doesn't read gets no PRF output, and the sign-in goes on without.</summary>
    static Prf ReadPrf(byte[] extensions)
    {
        byte[][] any = [];
        var each = new Dictionary<string, byte[][]>();
        try
        {
            var r = new CborReader(extensions, CborConformanceMode.Lax);
            ReadTextMap(r, k =>
            {
                if (k != "prf") { r.SkipValue(); return; }
                ReadTextMap(r, k =>
                {
                    if (k == "eval") any = ReadSalts(r);
                    else if (k == "evalByCredential")
                    {
                        r.ReadStartMap();
                        while (r.PeekState() != CborReaderState.EndMap) each[Convert.ToHexString(r.ReadByteString())] = ReadSalts(r);
                        r.ReadEndMap();
                    }
                    else r.SkipValue();
                });
            });
            return new Prf(any, each);
        }
        catch (Exception e) when (e is CborContentException or InvalidOperationException) { return new Prf([], []); }
    }

    static byte[][] ReadSalts(CborReader r)
    {
        byte[]? first = null, second = null;
        ReadTextMap(r, k => { if (k == "first") first = r.ReadByteString(); else if (k == "second") second = r.ReadByteString(); else r.SkipValue(); });
        return first == null ? [] : second == null ? [first] : [first, second];
    }

    /// <summary>
    /// The authenticatorMakeCredential reply, {1: "none", 2: authData, 3: {}}, from the WebAuthn attestation object
    /// ({"fmt": "none", "attStmt": {}, "authData": …}) Plaintext makes, and with
    /// <paramref name="prf"/> 6: {"prf": {"enabled": true}}. Windows doesn't say whether the site asked for PRF, and passes
    /// that on only when it did.
    /// </summary>
    public static byte[] MakeCredentialReply(byte[] attestationObject, bool prf)
    {
        byte[]? authData = null;
        var r = new CborReader(attestationObject);
        ReadTextMap(r, k => { if (k == "authData") authData = r.ReadByteString(); else r.SkipValue(); });
        var w = new CborWriter(CborConformanceMode.Ctap2Canonical);
        w.WriteStartMap(prf ? 4 : 3);
        w.WriteInt32(1); w.WriteTextString("none");
        w.WriteInt32(2); w.WriteByteString(authData ?? throw new CborContentException("an attestation object without authData"));
        w.WriteInt32(3); w.WriteStartMap(0); w.WriteEndMap();
        if (prf)
        {
            w.WriteInt32(6);
            w.WriteStartMap(1); w.WriteTextString("prf");
            w.WriteStartMap(1); w.WriteTextString("enabled"); w.WriteBoolean(true); w.WriteEndMap();
            w.WriteEndMap();
        }
        w.WriteEndMap();
        return w.Encode();
    }

    /// <summary>The authenticatorGetAssertion reply: the credential, authData, the signature, the user's handle and any PRF
    /// outputs, as 8: {"prf": {"results": {"first": …, "second"?: …}}}.</summary>
    public static byte[] GetAssertionReply(byte[] credentialId, byte[] authData, byte[] signature, byte[] userHandle, string userName, byte[][] prf)
    {
        var w = new CborWriter(CborConformanceMode.Ctap2Canonical);
        w.WriteStartMap(prf.Length > 0 ? 5 : 4);
        w.WriteInt32(1);
        w.WriteStartMap(2); w.WriteTextString("id"); w.WriteByteString(credentialId); w.WriteTextString("type"); w.WriteTextString("public-key"); w.WriteEndMap();
        w.WriteInt32(2); w.WriteByteString(authData);
        w.WriteInt32(3); w.WriteByteString(signature);
        w.WriteInt32(4);
        w.WriteStartMap(userName.Length > 0 ? 2 : 1);
        w.WriteTextString("id"); w.WriteByteString(userHandle);
        if (userName.Length > 0) { w.WriteTextString("name"); w.WriteTextString(userName); }
        w.WriteEndMap();
        if (prf.Length > 0)
        {
            w.WriteInt32(8);
            w.WriteStartMap(1); w.WriteTextString("prf");
            w.WriteStartMap(1); w.WriteTextString("results");
            w.WriteStartMap(prf.Length);
            w.WriteTextString("first"); w.WriteByteString(prf[0]);
            if (prf.Length > 1) { w.WriteTextString("second"); w.WriteByteString(prf[1]); }
            w.WriteEndMap(); w.WriteEndMap(); w.WriteEndMap();
        }
        w.WriteEndMap();
        return w.Encode();
    }

    static List<byte[]> ReadCredentials(CborReader r)
    {
        var ids = new List<byte[]>();
        ReadArray(r, () =>
        {
            byte[]? id = null;
            ReadTextMap(r, k => { if (k == "id") id = r.ReadByteString(); else r.SkipValue(); });
            if (id != null) ids.Add(id);
        });
        return ids;
    }

    static void ReadIntMap(CborReader r, Action<long> value)
    {
        r.ReadStartMap();
        while (r.PeekState() != CborReaderState.EndMap) value(r.ReadInt64());
        r.ReadEndMap();
    }

    static void ReadTextMap(CborReader r, Action<string> value)
    {
        r.ReadStartMap();
        while (r.PeekState() != CborReaderState.EndMap) value(r.ReadTextString());
        r.ReadEndMap();
    }

    static void ReadArray(CborReader r, Action item)
    {
        r.ReadStartArray();
        while (r.PeekState() != CborReaderState.EndArray) item();
        r.ReadEndArray();
    }
}
