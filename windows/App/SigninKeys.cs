using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Account → Security keys for signing in (DESIGN "Signing in with a security key"), as Android's: the keys a new device
/// needs besides the password and Secret Key, Add (Windows asks the key, as for the CLI), Remove, the recovery codes
/// once (with the first key, or made new), and refusing the approval page (direct-only). Each change takes the password.
/// Signing in still goes through the server's approval page or a recovery code, and only a code when direct-only.
/// </summary>
sealed class SigninKeysSection(Model model, string account)
{
    readonly Border host = new();
    SigninKeysData? keys;
    string? error;
    int loads;

    public UIElement View => host;
    /// <summary>Turning direct-only on signed devices out: the page's list of them reads again.</summary>
    public Action? SessionsEnded { get; init; }

    XamlRoot Root => host.XamlRoot;

    public async Task Load()
    {
        var n = ++loads;
        SigninKeysData? k = null;
        string? e = null;
        try { k = await model.Call(c => c.SigninKeys(account)); }
        catch (Exception x) { e = Text.Error(x); }
        if (n != loads) return;
        (keys, error) = (k, e);
        Build();
    }

    void Build()
    {
        var col = Col(8, Label("Security keys for signing in").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        host.Child = col;
        // Before anything from the server: they need none, and a failed read mustn't hide them.
        if (model.UnseenCodes(account) is { } unseen)
        {
            col.Children.Add(Note("Your recovery codes are waiting to be saved. They're shown only until you press Done."));
            col.Children.Add(Primary("Show recovery codes", () => _ = ShowCodes(unseen)).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            _ = ShowCodes(unseen);
        }
        if (error != null)
        {
            col.Children.Add(ErrorNote(error));
            col.Children.Add(Secondary("Try again", () => _ = Load()).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
            return;
        }
        if (keys is not { } k)
        {
            col.Children.Add(new ProgressRing { IsActive = true, Width = 24, Height = 24, HorizontalAlignment = HorizontalAlignment.Left });
            return;
        }
        if (k.Keys.Length > 0)
        {
            var list = Col(0);
            foreach (var key in k.Keys)
            {
                var row = Spread(Col(0, T(key.Name, 15), Muted($"Added {Text.Day(key.Added)}", 12)).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
                    new Button
                    {
                        Content = T("Remove", 14, P.Danger),
                        Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                        BorderThickness = new Thickness(0),
                    }.Also(b =>
                    {
                        AutomationProperties.SetName(b, $"Remove {key.Name}");
                        b.Click += (_, _) => Dialogs.Run(model, () => Remove(key, last: k.Keys.Length == 1));
                    }));
                row.MinHeight = 52;
                list.Children.Add(row);
            }
            col.Children.Add(Card(list, 12));
        }
        col.Children.Add(Muted(k.Keys.Length == 0
            ? "Signing in on a new device needs only your password and Secret Key. With a security key added, it needs the key too."
            : $"Signing in on a new device needs one of these keys, besides your password and Secret Key. {Text.Count(k.CodesLeft, "recovery code", "recovery codes")} left."));
        var hasSk = model.Store.SecretKey(account) != null;
        col.Children.Add(Secondary("Add a security key", () => Dialogs.Run(model, () => Add(k.Keys)), hasSk, Symbol.Permissions)
            .Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        if (k.Keys.Length == 0) return;
        col.Children.Add(Secondary("New recovery codes", () => Dialogs.Run(model, NewCodes), hasSk, Symbol.Refresh)
            .Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        var direct = new ToggleSwitch { Header = "Refuse sign-ins approved on the server's page", IsOn = k.DirectOnly, IsEnabled = hasSk };
        direct.Toggled += (_, _) => { if (direct.IsOn != k.DirectOnly) Dialogs.Run(model, () => DirectOnly(direct.IsOn)); };
        col.Children.Add(direct);
        col.Children.Add(Muted("Then only a key asked by the device signing in (the Plaintext CLI, the browser extension, this app and the other desktop and Android apps, or the web app at your server's own address), or a recovery code, finishes a sign-in, so nobody can trick you into approving theirs. The iPhone, iPad and Mac app can then sign in only with a recovery code. Turning it on signs out the devices your key didn't let in.", 12));
    }

    /// <summary>The password, then the new codes show as the first key's do, kept through a lock until Done.</summary>
    Task NewCodes() => Change("New recovery codes?", "The recovery codes you have now stop working, and the new ones show once.", "Make new codes",
        pw => model.NewRecoveryCodes(account, pw), null);

    /// <summary>Turn direct-only on or off with the password; a cancel or a refusal puts the switch back.</summary>
    Task DirectOnly(bool on) => on
        ? Change("Refuse the approval page?", "Sign-ins approved on the server's page stop working, and the devices your key didn't let in are signed out. Signing in on a PC then takes your key itself, or a recovery code.", "Refuse",
            async pw => { await model.SetSigninDirectOnly(account, pw, true); SessionsEnded?.Invoke(); }, "The approval page is refused now")
        : Change("Allow the approval page again?", "Sign-ins can then be approved on the server's page with your key again.", "Allow",
            pw => model.SetSigninDirectOnly(account, pw, false), "The approval page works again");

    /// <summary>A change to the sign-in keys signed with the password, then the section again (with any codes it made).</summary>
    async Task Change(string title, string text, string confirm, Func<string, Task> change, string? done)
    {
        var error = SharingPage.ErrorText();
        var password = Password("Password", "", _ => { });
        var d = SharingPage.Sheet(Root, title, Col(12, T(text), password, error), confirm, error, async () =>
        {
            await change(password.Password);
            password.Password = "";
            if (done != null) model.Flash(done);
            return true;
        }, () => password.Password.Length > 0);
        password.PasswordChanged += (_, _) => d.IsPrimaryButtonEnabled = password.Password.Length > 0;
        password.Loaded += (_, _) => password.Focus(FocusState.Programmatic);
        try { await d.ShowAsync(); }
        finally { await Load(); }
    }

    /// <summary>Name it, give the password, then Windows asks the key twice: once to make the login, once to prove it.</summary>
    async Task Add(SigninKeyData[] have)
    {
        var error = SharingPage.ErrorText();
        var name = new TextBox { Header = "Name", Text = have.Length == 0 ? "YubiKey" : $"YubiKey {have.Length + 1}", MaxLength = 64, CornerRadius = new CornerRadius(8) };
        var password = Password("Password", "", _ => { });
        var form = Col(12,
            name,
            password,
            Muted("Your current Plaintext password, the one you unlock with. It signs this change, so nobody holding your unlocked PC can add a key of their own.", 12),
            Muted(have.Length == 0
                ? "Once it's added, signing in on a new device needs this key too, besides your password and Secret Key. You'll get recovery codes for when you don't have it."
                : "Any one of your keys will sign in, so a spare kept somewhere safe covers a lost one. Your recovery codes stay the same.", 12),
            Muted("Windows then asks for the key twice: plug it in and touch it each time, and type its PIN if it asks.", 12),
            error);
        var d = SharingPage.Sheet(Root, "Add a security key", form, "Add", error, async () =>
        {
            // Read here: the controls belong to this thread, the calls run on another.
            var (n, pw) = (name.Text.Trim(), password.Password);
            var codes = await model.AddSigninKey(account, pw, n, new WindowsSecurityKey(MainWindow.Instance.Hwnd, model), (byte[][])[.. have.Select(k => k.Id)]);
            password.Password = "";
            if (codes.Length == 0) model.Flash($"Added {n}");
            return true;
        }, Ready);
        bool Ready() => name.Text.Trim().Length > 0 && password.Password.Length > 0 && model.Store.SecretKey(account) != null;
        name.TextChanged += (_, _) => d.IsPrimaryButtonEnabled = Ready();
        password.PasswordChanged += (_, _) => d.IsPrimaryButtonEnabled = Ready();
        password.Loaded += (_, _) => password.Focus(FocusState.Programmatic);
        await d.ShowAsync();
        await Load(); // the new key, and its recovery codes if it's the first
    }

    bool showingCodes;

    /// <summary>
    /// The recovery codes, until the person says they saved them: only Done closes it, and a lock that does keeps them
    /// (Model) for the next time this section shows.
    /// </summary>
    async Task ShowCodes(string[] codes)
    {
        // Never over the lock screen: a read that failed because Plaintext locked still redraws this section.
        if (showingCodes || Root == null || model.Locked || model.Account(account) == null) return;
        showingCodes = true;
        try
        {
            var d = new ContentDialog
            {
                XamlRoot = Root,
                Title = "Recovery codes",
                Content = new ScrollViewer
                {
                    Content = Col(12,
                        T("Each one signs in once in place of your key. Write them down now and keep them apart from your keys: they won't be shown again."),
                        Card(T(string.Join("\n", codes), 15, mono: true).Also(t => t.IsTextSelectionEnabled = true), 12),
                        Secondary("Copy", () => model.Copy(string.Join("\r\n", codes), "Recovery codes"), icon: Symbol.Copy).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left)),
                    MinWidth = 360,
                },
                PrimaryButtonText = "Done",
                DefaultButton = ContentDialogButton.None, // a stray Enter doesn't close the only view of them
            };
            // Escape doesn't close it either; a lock does, and they're kept for after it.
            d.Closing += (_, e) => { if (e.Result != ContentDialogResult.Primary && !model.Locked) e.Cancel = true; };
            if (await d.ShowAsync() == ContentDialogResult.Primary)
            {
                // Only these: newer ones made meanwhile still wait.
                if (ReferenceEquals(model.UnseenCodes(account), codes)) model.CodesSeen(account);
                Build();
            }
        }
        catch (Exception) { /* another dialog is open: Show recovery codes stays on the page */ }
        finally { showingCodes = false; }
    }

    Task Remove(SigninKeyData key, bool last) => Change($"Remove {key.Name}?",
        last ? "It's the last one, so signing in won't need a key any more, and the recovery codes stop working." : "Signing in won't take this key any more.",
        "Remove", pw => model.RemoveSigninKey(account, pw, key.Id, last), $"Removed {key.Name}");
}

/// <summary>
/// A FIDO2 security key, asked through webauthn.dll as the CLI does on Windows (only administrators may open FIDO devices
/// directly): Windows shows its own prompt, asks for the key's PIN when it needs one, and never offers Windows Hello
/// here (cross-platform only). The calls block, so they run on the thread pool, parented to Plaintext's window.
/// </summary>
sealed class WindowsSecurityKey(IntPtr window, Model model) : ISecurityKey
{
    /// <summary>Long enough to find the key, type its PIN and touch it; the proof inside the two minutes the server takes it for.</summary>
    const uint Timeout = 120_000, ProofTimeout = 90_000;
    const uint CrossPlatform = 2, UvPreferred = 2, UvDiscouraged = 3, AttestationNone = 1;

    public Task<byte[]> Register(SigninKeyRequest r, IReadOnlyList<byte[]> exclude) => Prompt(() => Make(window, r, exclude));

    public async Task<(byte[] AuthData, byte[] Signature)> Prove(string rpId, SigninKeyProof p)
    {
        var (_, authData, signature) = await Prompt(() => Get(window, rpId, new[] { p.CredentialId }, p.ClientData, ProofTimeout));
        return (authData, signature);
    }

    public Task<(byte[] Id, byte[] AuthData, byte[] Signature)> SignIn(PendingKeyRequest r) => Prompt(() => Get(window, r.RpId, r.CredentialIds, r.ClientData, Timeout));

    static unsafe byte[] Make(IntPtr window, SigninKeyRequest r, IReadOnlyList<byte[]> exclude)
    {
        // Only the key's authenticatorData goes to the server, so this clientDataJSON (which Windows hashes itself) is
        // the CLI's: a fresh challenge, signed nowhere.
        var cd = Encoding.UTF8.GetBytes($"{{\"type\":\"webauthn.create\",\"challenge\":\"{Convert.ToBase64String(RandomNumberGenerator.GetBytes(32)).TrimEnd('=').Replace('+', '-').Replace('/', '_')}\",\"origin\":\"https://{r.RpId}\",\"crossOrigin\":false}}");
        var items = Pin(exclude, out var pins);
        try
        {
            fixed (char* rpId = r.RpId + "\0", userName = r.UserName + "\0", pk = PublicKey, sha = Sha256)
            fixed (byte* userId = r.UserId, cdp = cd)
            fixed (Credential* creds = items)
            {
                for (var i = 0; i < items.Length; i++) creds[i].Type = pk;
                var rp = new RpEntity { Version = 1, Id = rpId, Name = rpId };
                var user = new UserEntity { Version = 1, CbId = (uint)r.UserId.Length, PbId = userId, Name = userName, DisplayName = userName };
                // ES256 and EdDSA, what the server takes.
                var algs = stackalloc CoseParameter[2];
                algs[0] = new CoseParameter { Version = 1, Type = pk, Alg = -7 };
                algs[1] = new CoseParameter { Version = 1, Type = pk, Alg = -8 };
                var parameters = new CoseParameters { Count = 2, Items = algs };
                var client = new ClientData { Version = 1, Cb = (uint)cd.Length, Pb = cdp, HashAlgId = sha };
                var o = new MakeOptions
                {
                    Version = 1, TimeoutMs = Timeout, Credentials = new Credentials { Count = (uint)items.Length, Items = creds },
                    Attachment = CrossPlatform, UserVerification = UvPreferred, Attestation = AttestationNone,
                };
                Attestation* att = null;
                var hr = WebAuthNAuthenticatorMakeCredential(window, &rp, &user, &parameters, &client, &o, &att);
                try
                {
                    if (hr < 0 || att == null) throw Failed(hr);
                    return new Span<byte>(att->PbAuthenticatorData, (int)att->CbAuthenticatorData).ToArray();
                }
                finally { if (att != null) WebAuthNFreeCredentialAttestation(att); }
            }
        }
        finally { foreach (var h in pins) h.Free(); }
    }

    /// <summary>An answer to <paramref name="clientData"/> from whichever of <paramref name="ids"/> the key holds: that credential, authenticatorData and signature.</summary>
    static unsafe (byte[] Id, byte[] AuthData, byte[] Signature) Get(IntPtr window, string rpId, IReadOnlyList<byte[]> ids, byte[] clientData, uint timeout)
    {
        var items = Pin(ids, out var pins);
        try
        {
            // The clientDataJSON Rust made, whose SHA-256 the server checks: Windows hashes it the same way.
            fixed (char* rp = rpId + "\0", pk = PublicKey, sha = Sha256)
            fixed (byte* cdp = clientData)
            fixed (Credential* creds = items)
            {
                for (var i = 0; i < items.Length; i++) creds[i].Type = pk;
                var client = new ClientData { Version = 1, Cb = (uint)clientData.Length, Pb = cdp, HashAlgId = sha };
                // No PIN unless the key wants one for every use (alwaysUv), as signing in with the CLI.
                var o = new GetOptions
                {
                    Version = 1, TimeoutMs = timeout, Credentials = new Credentials { Count = (uint)items.Length, Items = creds },
                    Attachment = CrossPlatform, UserVerification = UvDiscouraged,
                };
                Assertion* a = null;
                var hr = WebAuthNAuthenticatorGetAssertion(window, rp, &client, &o, &a);
                try
                {
                    if (hr < 0 || a == null) throw Failed(hr);
                    // A key may leave the credential out when there was only one to choose from.
                    var id = a->Credential.CbId > 0 ? new Span<byte>(a->Credential.PbId, (int)a->Credential.CbId).ToArray()
                        : ids.Count == 1 ? ids[0] : throw new UserError("The security key didn't say which of its logins answered. Try again.");
                    return (id, new Span<byte>(a->PbAuthenticatorData, (int)a->CbAuthenticatorData).ToArray(), new Span<byte>(a->PbSignature, (int)a->CbSignature).ToArray());
                }
                finally { if (a != null) WebAuthNFreeAssertion(a); }
            }
        }
        finally { foreach (var h in pins) h.Free(); }
    }

    /// <summary>Windows' prompt takes the focus: "Lock immediately" waits for it, as for Windows Hello's.</summary>
    async Task<T> Prompt<T>(Func<T> ask)
    {
        if (!NativeLibrary.TryLoad("webauthn.dll", typeof(WindowsSecurityKey).Assembly, DllImportSearchPath.System32, out _)) throw new UserError("This version of Windows can't use security keys. Update Windows, then try again.");
        model.External = true;
        try { return await Task.Run(ask); }
        finally { model.External = false; }
    }

    /// <summary>The credentials as webauthn.h lays them out, their ids pinned until <paramref name="pins"/> are freed (the type is set once pinned).</summary>
    static unsafe Credential[] Pin(IReadOnlyList<byte[]> ids, out GCHandle[] pins)
    {
        pins = [.. ids.Select(id => GCHandle.Alloc(id, GCHandleType.Pinned))];
        var items = new Credential[ids.Count];
        for (var i = 0; i < items.Length; i++) items[i] = new Credential { Version = 1, CbId = (uint)ids[i].Length, PbId = (byte*)pins[i].AddrOfPinnedObject() };
        return items;
    }

    /// <summary>What Windows' error name means, worded for people.</summary>
    static unsafe Exception Failed(int hr)
    {
        var p = hr < 0 ? WebAuthNGetErrorName(hr) : null;
        var name = p != null ? new string(p) : "";
        return new UserError(name switch
        {
            "NotAllowedError" => "Windows got no answer from the security key: it was cancelled, it timed out, or the key plugged in can't do this. Try again.",
            "InvalidStateError" => "This key is already added to this account.",
            "NotSupportedError" => "This security key can't make the kind of login Plaintext uses. Try another key.",
            _ => "The security key didn't work. Try again, or try another key.",
        });
    }

    static readonly string PublicKey = "public-key\0", Sha256 = "SHA-256\0";

    // webauthn.h's structures at the versions used here (1), x64. Windows fills the last two.
#pragma warning disable CS0649
    unsafe struct RpEntity { public uint Version; public char* Id, Name, Icon; }
    unsafe struct UserEntity { public uint Version, CbId; public byte* PbId; public char* Name, Icon, DisplayName; }
    unsafe struct CoseParameter { public uint Version; public char* Type; public int Alg; }
    unsafe struct CoseParameters { public uint Count; public CoseParameter* Items; }
    unsafe struct ClientData { public uint Version, Cb; public byte* Pb; public char* HashAlgId; }
    unsafe struct Credential { public uint Version, CbId; public byte* PbId; public char* Type; }
    unsafe struct Credentials { public uint Count; public Credential* Items; }
    unsafe struct Extensions { public uint Count; public IntPtr Items; }
    unsafe struct MakeOptions
    {
        public uint Version, TimeoutMs;
        public Credentials Credentials;
        public Extensions Extensions;
        public uint Attachment;
        public int RequireResidentKey;
        public uint UserVerification, Attestation, Flags;
    }
    unsafe struct GetOptions
    {
        public uint Version, TimeoutMs;
        public Credentials Credentials;
        public Extensions Extensions;
        public uint Attachment, UserVerification, Flags;
    }
    /// <summary>The start of WEBAUTHN_CREDENTIAL_ATTESTATION, which is all that's read.</summary>
    unsafe struct Attestation { public uint Version; public char* FormatType; public uint CbAuthenticatorData; public byte* PbAuthenticatorData; }
    /// <summary>The start of WEBAUTHN_ASSERTION.</summary>
    unsafe struct Assertion { public uint Version, CbAuthenticatorData; public byte* PbAuthenticatorData; public uint CbSignature; public byte* PbSignature; public Credential Credential; }

#pragma warning restore CS0649

    [DllImport("webauthn.dll"), DefaultDllImportSearchPaths(DllImportSearchPath.System32)] static extern unsafe int WebAuthNAuthenticatorMakeCredential(IntPtr hwnd, RpEntity* rp, UserEntity* user, CoseParameters* parameters, ClientData* client, MakeOptions* options, Attestation** attestation);
    [DllImport("webauthn.dll"), DefaultDllImportSearchPaths(DllImportSearchPath.System32)] static extern unsafe int WebAuthNAuthenticatorGetAssertion(IntPtr hwnd, char* rpId, ClientData* client, GetOptions* options, Assertion** assertion);
    [DllImport("webauthn.dll"), DefaultDllImportSearchPaths(DllImportSearchPath.System32)] static extern unsafe void WebAuthNFreeCredentialAttestation(Attestation* attestation);
    [DllImport("webauthn.dll"), DefaultDllImportSearchPaths(DllImportSearchPath.System32)] static extern unsafe void WebAuthNFreeAssertion(Assertion* assertion);
    [DllImport("webauthn.dll"), DefaultDllImportSearchPaths(DllImportSearchPath.System32)] static extern unsafe char* WebAuthNGetErrorName(int hr);
}
