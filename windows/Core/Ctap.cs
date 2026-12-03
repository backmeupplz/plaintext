using System.Formats.Cbor;

namespace Plaintext;

/// <summary>
/// The CTAP2 messages Windows hands a passkey provider (authenticatorMakeCredential and authenticatorGetAssertion, as
/// CBOR) and the replies it takes back. Only what Plaintext's passkeys do: ES256, no extensions.
/// </summary>
internal static class Ctap
{
    public sealed record MakeCredential(byte[] ClientDataHash, string RpId, string RpName, byte[] UserId, string UserName, bool Es256, List<byte[]> Exclude);
    public sealed record GetAssertion(string RpId, byte[] ClientDataHash, List<byte[]> Allow);

    /// <summary>authenticatorGetInfo: CTAP 2.0/2.1, a discoverable, user-verifying, internal authenticator for ES256.</summary>
    public static byte[] Info(Guid aaguid)
    {
        var w = new CborWriter(CborConformanceMode.Ctap2Canonical);
        w.WriteStartMap(5);
        w.WriteInt32(1);
        w.WriteStartArray(2); w.WriteTextString("FIDO_2_0"); w.WriteTextString("FIDO_2_1"); w.WriteEndArray();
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
                case 2: ReadTextMap(r, k => { if (k == "id") rpId = r.ReadTextString(); else if (k == "name") rpName = r.ReadTextString(); else r.SkipValue(); }); break;
                case 3: ReadTextMap(r, k => { if (k == "id") userId = r.ReadByteString(); else if (k == "name") userName = r.ReadTextString(); else r.SkipValue(); }); break;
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
        var r = new CborReader(cbor, CborConformanceMode.Lax);
        ReadIntMap(r, key =>
        {
            switch (key)
            {
                case 1: rpId = r.ReadTextString(); break;
                case 2: hash = r.ReadByteString(); break;
                case 3: allow = ReadCredentials(r); break;
                default: r.SkipValue(); break;
            }
        });
        if (hash == null || rpId == null) throw new CborContentException("authenticatorGetAssertion without its rpId or clientDataHash");
        return new GetAssertion(rpId, hash, allow);
    }

    /// <summary>
    /// The authenticatorMakeCredential reply, {1: "none", 2: authData, 3: {}}, from the WebAuthn attestation object
    /// ({"fmt": "none", "attStmt": {}, "authData": …}) Plaintext makes.
    /// </summary>
    public static byte[] MakeCredentialReply(byte[] attestationObject)
    {
        byte[]? authData = null;
        var r = new CborReader(attestationObject);
        ReadTextMap(r, k => { if (k == "authData") authData = r.ReadByteString(); else r.SkipValue(); });
        var w = new CborWriter(CborConformanceMode.Ctap2Canonical);
        w.WriteStartMap(3);
        w.WriteInt32(1); w.WriteTextString("none");
        w.WriteInt32(2); w.WriteByteString(authData ?? throw new CborContentException("an attestation object without authData"));
        w.WriteInt32(3); w.WriteStartMap(0); w.WriteEndMap();
        w.WriteEndMap();
        return w.Encode();
    }

    /// <summary>The authenticatorGetAssertion reply: the credential, authData, the signature and the user's handle.</summary>
    public static byte[] GetAssertionReply(byte[] credentialId, byte[] authData, byte[] signature, byte[] userHandle, string userName)
    {
        var w = new CborWriter(CborConformanceMode.Ctap2Canonical);
        w.WriteStartMap(4);
        w.WriteInt32(1);
        w.WriteStartMap(2); w.WriteTextString("id"); w.WriteByteString(credentialId); w.WriteTextString("type"); w.WriteTextString("public-key"); w.WriteEndMap();
        w.WriteInt32(2); w.WriteByteString(authData);
        w.WriteInt32(3); w.WriteByteString(signature);
        w.WriteInt32(4);
        w.WriteStartMap(userName.Length > 0 ? 2 : 1);
        w.WriteTextString("id"); w.WriteByteString(userHandle);
        if (userName.Length > 0) { w.WriteTextString("name"); w.WriteTextString(userName); }
        w.WriteEndMap();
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
