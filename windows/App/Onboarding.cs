using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using Windows.Storage.Pickers;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Welcome → Server → Create account → Emergency Kit → Windows Hello, or Welcome → Server → username → Secret Key →
/// password. Also Settings → Add account, and with <c>signIn</c> the lock screen's sign-in, which starts at Server and
/// leads to signing in, with creating an account as the secondary choice there. It holds the password only while typed.
/// </summary>
sealed class OnboardingScreen : IScreen
{
    enum Step { Welcome, Server, Create, Kit, Hello, Username, SecretKey, Password }

    readonly Model model;
    readonly bool adding, signIn;
    readonly Action? onClose;
    readonly Border view = new();
    readonly List<Step> path = [];
    Step step = Step.Welcome;

    bool create = true, useCloud;
    string custom = "", server = "", username = "", password = "", invite = "", secretKey = "";
    ServerInfo? info;
    SignupResult? signup;
    LoginResult? login;
    /// <summary>Saving the new account's login in its Personal vault: whether the kit got attached, or the failure.</summary>
    (bool Attached, Exception? Error)? accountLogin;
    bool kitSaved, busy;
    string? error;
    int attempt;

    public OnboardingScreen(Model model, bool adding, bool signIn, Action? onClose)
    {
        this.model = model;
        this.adding = adding;
        this.signIn = signIn;
        this.onClose = onClose;
        if (signIn) Go(Step.Server); else Show();
    }

    public UIElement View => view;

    // The kit and Windows Hello steps change with the model (the login saved in the vault, the work running).
    public void Refresh()
    {
        if (step is Step.Kit or Step.Hello) Show();
        // The security key step was cancelled: back to the password.
        else if (step == Step.Password && keySk != null && model.KeyPage == null) { keySk = null; Show(); }
    }

    public bool Shortcut(Windows.System.VirtualKey key, Windows.System.VirtualKeyModifiers mods)
    {
        if (key != Windows.System.VirtualKey.Escape || busy || step is Step.Kit or Step.Hello) return false;
        Back();
        return true;
    }

    void Go(Step s) { path.Add(step); step = s; error = null; Show(); }

    void Back()
    {
        // The lock screen's sign-in starts at Server: backing out of it closes.
        if (path.Count == 0 || (signIn && path.Count == 1)) { onClose?.Invoke(); return; }
        step = path[^1];
        path.RemoveAt(path.Count - 1);
        error = null;
        Show();
    }

    void Show() => view.Child = step switch
    {
        Step.Welcome => Welcome(),
        Step.Server => ServerStep(),
        Step.Create => CreateStep(),
        Step.Kit => KitStep(),
        Step.Hello => HelloStep(),
        Step.Username => UsernameStep(),
        Step.SecretKey => SecretKeyStep(),
        _ => PasswordStep(),
    };

    /// <summary>A step: back, title, subtitle, its fields, then its actions.</summary>
    UIElement Page(string title, string subtitle, bool canGoBack, UIElement?[] body, params UIElement?[] actions)
    {
        var col = Col(16);
        if (canGoBack)
        {
            var back = Icon(Microsoft.UI.Xaml.Controls.Symbol.Back, "Back", Back);
            back.HorizontalAlignment = HorizontalAlignment.Left;
            back.IsEnabled = !busy;
            col.Children.Add(back);
        }
        col.Children.Add(Title(title));
        if (subtitle.Length > 0) col.Children.Add(Muted(subtitle, 15));
        foreach (var b in body) if (b != null) col.Children.Add(b);
        var acts = Col(10, actions);
        acts.Margin = new Thickness(0, 12, 0, 0);
        col.Children.Add(acts);
        return Ui.Page(col, 560, 32);
    }

    UIElement Welcome()
    {
        var col = Col(20,
            Wordmark(44).Also(w => w.HorizontalAlignment = HorizontalAlignment.Center),
            T(adding ? "Add an account on any server: your family's, your work's, or Plaintext Cloud."
                : "Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext.",
                17, P.Muted).Also(t => t.TextAlignment = TextAlignment.Center),
            Col(12,
                Primary("Create account", () => { create = true; Go(Step.Server); }),
                Secondary("Sign in", () => { create = false; Go(Step.Server); })).Also(c => c.Margin = new Thickness(0, 24, 0, 0)),
            onClose == null ? null : Link("Cancel", onClose));
        col.MaxWidth = 440;
        col.VerticalAlignment = VerticalAlignment.Center;
        col.HorizontalAlignment = HorizontalAlignment.Center;
        return new Grid { Children = { col }, Padding = new Thickness(24) };
    }

    UIElement ServerStep()
    {
        var cloud = Ffi.CloudServer();
        var recents = model.Store.RecentServers.Where(r => r != cloud).ToList();
        var errorText = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, Text = error ?? "", FontSize = 13 };
        var insecureNote = new ContentControl();
        var slow = Col(4);
        Button cont = null!;
        void Update()
        {
            cont.IsEnabled = !busy && (useCloud || custom.Trim().Length > 0);
            bool insecure;
            try { insecure = !useCloud && Ffi.ServerAddress(custom).Insecure; } catch (PlaintextException) { insecure = false; }
            insecureNote.Content = insecure ? Note("Without https, anyone on your network can see which server you use.") : null;
        }
        var address = Field("Server address", custom, v => { custom = v; errorText.Text = ""; Update(); }, "vault.example.com", mono: true);
        AutomationProperties.SetHelpText(address, "A domain, an IP address or a Tailscale name, with a port if it needs one.");
        OnEnter(address, () => Next(!signIn && create));
        var addressBox = Col(6, address, Muted("A domain, an IP address or a Tailscale name, with a port if it needs one.", 12), insecureNote);
        if (recents.Count > 0)
        {
            addressBox.Children.Add(Label("Recent").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            foreach (var r in recents) addressBox.Children.Add(new HyperlinkButton { Content = T(r, 13, P.Accent, mono: true) }.Also(h => h.Click += (_, _) => address.Text = r));
        }
        addressBox.Visibility = useCloud ? Visibility.Collapsed : Visibility.Visible;
        cont = Primary("Continue", () => Next(!signIn && create), useCloud || custom.Trim().Length > 0);
        RadioButton Choice(bool selected, string title, string detail, string glyph)
        {
            var rb = new RadioButton
            {
                GroupName = "server",
                IsChecked = selected,
                Content = Row(14, Glyph(glyph, 24), Col(2, T(title, 15, semibold: true), Muted(detail).Also(t => t.MaxWidth = 420))),
                Padding = new Thickness(8, 12, 8, 12),
                HorizontalAlignment = HorizontalAlignment.Stretch,
            };
            AutomationProperties.SetName(rb, title);
            return rb;
        }
        var cloudChoice = Choice(useCloud, "Plaintext Cloud", "We run the server, so there's nothing to set up. Your vaults reach it already encrypted, and neither we nor anyone who breaks in can read them.", "\uE753");
        var ownChoice = Choice(!useCloud, "My own server", "The Plaintext server you or your family run. Your vaults reach it already encrypted too, so nobody who breaks in can read them.", "\uE968");
        cloudChoice.Checked += (_, _) => { useCloud = true; addressBox.Visibility = Visibility.Collapsed; Update(); };
        ownChoice.Checked += (_, _) => { useCloud = false; addressBox.Visibility = Visibility.Visible; Update(); };

        void Next(bool asCreate)
        {
            if (busy) return;
            create = asCreate;
            error = null;
            errorText.Text = "";
            ServerAddress a;
            try { a = Ffi.ServerAddress(useCloud ? cloud : custom); }
            catch (Exception e) { errorText.Text = Text.Error(e); return; }
            var mine = ++attempt;
            busy = true;
            Update();
            _ = Check();
            async Task Check()
            {
                var slowTimer = Task.Delay(8000).ContinueWith(_ => { }, TaskScheduler.FromCurrentSynchronizationContext());
                _ = slowTimer.ContinueWith(_ =>
                {
                    if (mine != attempt || !busy) return;
                    slow.Children.Clear();
                    slow.Children.Add(Spread(Muted($"Still connecting to {Text.Host(a.Url)}…", 12), Link("Stop waiting", () => { attempt++; busy = false; slow.Children.Clear(); Update(); })));
                }, TaskScheduler.FromCurrentSynchronizationContext());
                try
                {
                    var i = await model.Call(_ => Ffi.ServerInfo(a.Url));
                    if (mine != attempt) return;
                    server = a.Url;
                    info = i;
                    model.Store.RecentServers = (string[])[a.Url, .. model.Store.RecentServers.Where(x => x != a.Url)];
                    busy = false;
                    if (step == Step.Server) Go(create ? Step.Create : Step.Username);
                }
                catch (Exception e)
                {
                    if (mine != attempt) return;
                    errorText.Text = Text.SetupError(e, typedAddress: !useCloud);
                }
                finally
                {
                    if (mine == attempt) { busy = false; slow.Children.Clear(); Update(); }
                }
            }
        }
        Update();
        return Page(
            signIn ? "Sign in to your account" : "Where are your vaults?",
            signIn ? "Start with the server your account is on. Your Emergency Kit names it."
                : "Pick the server that keeps your encrypted vaults. You can add accounts on other servers later.",
            true,
            [cloudChoice, ownChoice, addressBox, errorText],
            cont,
            signIn ? Link("Create a new account instead", () => Next(true)) : null,
            slow);
    }

    UIElement CreateStep()
    {
        var first = info?.First == true;
        var setup = info?.Setup == true;
        var needsInvite = info?.Open == false && !first;
        var errorText = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        var meter = new ContentControl { HorizontalContentAlignment = HorizontalAlignment.Stretch };
        Button? go = null;
        bool Ready() => Ffi.ValidUsername(username.ToLowerInvariant()) && Ffi.PasswordStrength(password).Level >= 1
            && (!needsInvite || setup || invite.Trim().Length > 0) && (!setup || invite.Trim().Length > 0);
        void Update() { meter.Content = Strength(password); if (go != null) go.IsEnabled = Ready() && !busy; }

        var user = Field("Username", username, v => { username = v.ToLowerInvariant(); Update(); }, "alex");
        user.CharacterCasing = CharacterCasing.Lower;
        var pw = new TextBox { Header = Header("Password"), Text = password, PlaceholderText = "A long, memorable password", FontFamily = Mono, CornerRadius = new CornerRadius(8) };
        var hidden = new PasswordBox { Header = Header("Password"), Password = password, PlaceholderText = "A long, memorable password", FontFamily = Mono, CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(pw, "Password");
        AutomationProperties.SetName(hidden, "Password");
        var revealed = false;
        var pwHost = new ContentControl { Content = hidden, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        void SetPassword(string v, bool fromBox)
        {
            password = v;
            if (!fromBox) { pw.Text = v; hidden.Password = v; }
            Update();
        }
        pw.TextChanged += (_, _) => { if (pw.Text != password) { password = pw.Text; hidden.Password = password; Update(); } };
        hidden.PasswordChanged += (_, _) => { if (hidden.Password != password) { password = hidden.Password; pw.Text = password; Update(); } };
        Button eye = null!;
        void Reveal(bool on)
        {
            revealed = on;
            pwHost.Content = on ? pw : hidden;
            AutomationProperties.SetName(eye, on ? "Hide password" : "Show password");
            ToolTipService.SetToolTip(eye, on ? "Hide password" : "Show password");
        }
        eye = Icon(Symbol.View, "Show password", () => Reveal(!revealed));
        var wand = Icon(Symbol.Edit, "Generate a password", async () =>
        {
            if (await GeneratorDialog.Show(view.XamlRoot, model, GenScope.Account) is string g)
            {
                SetPassword(g, false);
                Reveal(true);
            }
        }, P.Accent);
        wand.Content = Glyph("\uE945", 16, P.Accent); // the wand
        eye.VerticalAlignment = wand.VerticalAlignment = VerticalAlignment.Bottom;
        var body = new List<UIElement?>
        {
            Col(6, user, Muted("Lowercase letters, digits, dots, dashes or underscores. People share vaults with you by this name.", 12)),
            Col(8, Spread(pwHost, eye, wand), meter, Muted("Not sure? The wand next to the eye suggests one that's easy to remember.", 12)),
        };
        if (setup)
        {
            body.Add(Col(6, Field("Setup code", invite, v => { invite = v; Update(); }, mono: true), Muted("The code the person who runs this server set, so nobody else can claim it first.", 12)));
        }
        else if (needsInvite)
        {
            body.Add(Col(6, Field("Invite code", invite, v => { invite = v; Update(); }, "Paste the invite code", mono: true), Muted("From the person who invited you. It also confirms who they are.", 12)));
        }
        if (first) body.Add(Note("Nobody has an account on this server yet, so yours becomes its admin.", warn: false));
        body.Add(errorText);

        go = Primary("Create account", () => _ = Create(), Ready());
        async Task Create()
        {
            if (busy || !Ready()) return;
            busy = true;
            errorText.Text = "";
            Update();
            var (srv, user, pass, code) = (server, username.ToLowerInvariant().Trim(), password, first && !setup ? "" : invite.Trim()); // a fresh server has no inviters
            try
            {
                var r = await model.AddAccount(c => c.Signup(srv, user, pass, code.Length == 0 ? null : code), r => (r.Account, r.SecretKey, r.Unlock));
                signup = r;
                // Best effort, with the password still at hand: signup has succeeded either way, and the kit shows meanwhile.
                if (r.Unlock == null) accountLogin = (false, new UserError("Not signed in"));
                else _ = SaveLogin(r, pass);
                password = "";
                busy = false;
                Go(Step.Kit);
            }
            catch (Exception e) { errorText.Text = Text.SetupError(e); }
            finally { busy = false; Update(); }
        }
        Update();
        return Page("Create your account", $"on {Text.Host(server)}", true, [.. body], go);
    }

    async Task SaveLogin(SignupResult r, string pass)
    {
        try
        {
            var attached = await model.Call(c =>
            {
                byte[]? kit;
                try { kit = Kit.Pdf(r.SecretKey, r.Account.Server, r.Account.Username); } catch (Exception) { kit = null; }
                return c.SaveAccountLogin(r.Account.Id, pass, r.SecretKey, kit);
            });
            accountLogin = (attached, null);
        }
        // Locked mid-save: it may have been pushed, so say nothing rather than "couldn't".
        catch (PlaintextException.Locked) { return; }
        catch (Exception e)
        {
            accountLogin = (false, e);
            // Past the kit step already: its note isn't there to say so.
            if (!model.Locked && step != Step.Kit) model.Say("Plaintext couldn't save a login for this account in your Personal vault. You can add it yourself.");
        }
        if (step == Step.Kit) Show();
    }

    UIElement KitStep()
    {
        var r = signup!;
        var body = new List<UIElement?>
        {
            Col(6, Label("Secret Key"), Card(T(r.SecretKey, 24, mono: true, semibold: true).Also(t =>
            {
                AutomationProperties.SetName(t, "Secret Key " + string.Join(" ", r.SecretKey.ToCharArray()));
            }), 16).Also(c => c.Background = P.Code)),
            Col(2, Label("Server"), T(r.Account.Server, 14, mono: true)),
            Col(2, Label("Username"), T(r.Account.Username, 14, mono: true)),
            r.Warning == null ? null : Note(r.Warning),
        };
        if (accountLogin is var (attached, err))
        {
            body.Add(err == null
                ? Note($"Your password and Secret Key are also in a login in your Personal vault{(attached ? ", with this kit attached" : ", but the kit couldn't be attached to it")}. Keep the kit outside the vault too: a copy inside can't open it.", warn: false)
                : Note("Plaintext couldn't save a login for this account in your Personal vault. Save the kit as usual; you can add the login yourself later."));
        }
        var buttons = new Grid { ColumnSpacing = 12 };
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        var save = Secondary("Save as PDF", () => _ = SaveKit(r.SecretKey, r.Account.Server, r.Account.Username), icon: Symbol.Save);
        var copy = Secondary("Copy as text", () =>
        {
            model.Copy(Kit.AsText(r.SecretKey, r.Account.Server, r.Account.Username), "Emergency Kit");
            kitSaved = true;
            Show();
        }, icon: Symbol.Copy);
        Grid.SetColumn(copy, 1);
        buttons.Children.Add(save);
        buttons.Children.Add(copy);
        return Page(
            "Save your Emergency Kit",
            "Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server, so keep this kit somewhere safe.",
            false, [.. body],
            buttons,
            Primary("I've saved it", () => Go(Step.Hello), kitSaved),
            kitSaved ? null : Muted("Save or copy the kit first.", 12).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center));
    }

    async Task SaveKit(string sk, string srv, string user)
    {
        if (await SaveKitFile(model, sk, srv, user))
        {
            kitSaved = true;
            Show();
        }
    }

    /// <summary>The Save dialog for the kit's PDF; true once it's written.</summary>
    public static async Task<bool> SaveKitFile(Model model, string sk, string srv, string user)
    {
        var picker = new FileSavePicker { SuggestedFileName = $"Plaintext Emergency Kit - {user}", SuggestedStartLocation = PickerLocationId.DocumentsLibrary };
        picker.FileTypeChoices.Add("PDF", [".pdf"]);
        WinRT.Interop.InitializeWithWindow.Initialize(picker, MainWindow.Instance.Hwnd);
        model.External = true;
        Windows.Storage.StorageFile? file;
        try { file = await picker.PickSaveFileAsync(); }
        finally { model.External = false; }
        if (file == null) return false;
        try
        {
            var pdf = Kit.Pdf(sk, srv, user);
            await File.WriteAllBytesAsync(file.Path, pdf);
            model.Flash("Emergency Kit saved");
            return true;
        }
        catch (Exception)
        {
            model.Say("Couldn't save the Emergency Kit there. Try another place.");
            return false;
        }
    }

    const string Finish = "onboarding/finish";

    UIElement HelloStep()
    {
        var available = model.HelloAvailable;
        var running = model.Running.Contains(Finish);
        void Done(bool on) => model.Act(Finish, async () =>
        {
            var open = true;
            if (signup != null) open = await model.Added(signup.Account, signup.Unlock, signup.SecretKey, on);
            else if (login != null) open = await model.Added(login.Account, login.Unlock, secretKey, on);
            secretKey = "";
            // Not after a lock meanwhile: it closed this screen, and whatever is open now isn't this one's to close.
            if (open) onClose?.Invoke();
        });
        var icon = Glyph("\uEB68", 72, P.Accent); // Windows Hello's face
        icon.HorizontalAlignment = HorizontalAlignment.Center;
        icon.Margin = new Thickness(0, 24, 0, 24);
        AutomationProperties.SetAccessibilityView(icon, Microsoft.UI.Xaml.Automation.Peers.AccessibilityView.Raw);
        return Page(
            "Unlock with Windows Hello",
            available
                ? "Open Plaintext with your face, fingerprint or PIN instead of typing your password each time. This doesn't store your password; the key that opens your vaults stays in this PC's security chip."
                : "This PC has no Windows Hello set up, so you'll type your password to unlock. You can turn it on later in Settings → Security once Windows Hello is set up in Windows Settings.",
            false, [icon],
            available ? Primary(running ? "Turning on Windows Hello…" : "Turn on Windows Hello", () => Done(true), !running) : null,
            Secondary(available ? "Not now" : "Continue", () => Done(false), !running));
    }

    UIElement UsernameStep()
    {
        Button next = null!;
        var user = Field("Username", username, v => { username = v.ToLowerInvariant(); next.IsEnabled = Ffi.ValidUsername(username); }, "alex");
        user.CharacterCasing = CharacterCasing.Lower;
        next = Primary("Continue", () => { if (Ffi.ValidUsername(username)) Go(Step.SecretKey); }, Ffi.ValidUsername(username));
        OnEnter(user, () => { if (Ffi.ValidUsername(username)) Go(Step.SecretKey); });
        return Page("Sign in", "Type the username on your Emergency Kit. Next, you'll type its Secret Key.", true, [user], next);
    }

    UIElement SecretKeyStep()
    {
        var errorText = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        Button next = null!;
        void Next()
        {
            try { secretKey = Ffi.NormalizeSecretKey(secretKey); Go(Step.Password); }
            catch (Exception e) { errorText.Text = Text.Error(e); }
        }
        var field = Field("Secret Key", secretKey, v => { secretKey = v; next.IsEnabled = v.Length >= 10; }, "A1-XXXXXX-…", mono: true);
        OnEnter(field, Next);
        next = Primary("Continue", Next, secretKey.Length >= 10);
        return Page("Enter your Secret Key", "It's on your Emergency Kit and starts with A1. Dashes and capitals don't matter.", true, [field, errorText], next);
    }

    UIElement PasswordStep()
    {
        var errorText = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        bool insecure;
        try { insecure = Ffi.ServerAddress(server).Insecure; } catch (PlaintextException) { insecure = false; }
        if (model.KeyPage != null && keySk != null)
        {
            var sk = keySk;
            return Page("Enter your password", Text.AccountLabel(server, username), false,
                [new KeyStep(model, async code =>
                {
                    login = await model.AddAccount(c => c.FinishLogin(code), r => (r.Account, sk, r.Unlock));
                    Go(Step.Hello);
                }).View]);
        }
        Button go = null!;
        var pw = Password("Password", password, v => { password = v; go.IsEnabled = v.Length > 0 && !busy; }, () => _ = SignIn());
        go = Primary("Sign in", () => _ = SignIn(), password.Length > 0);
        async Task SignIn()
        {
            if (password.Length == 0 || busy) return;
            busy = true;
            go.IsEnabled = false;
            errorText.Text = "";
            var (srv, sk, pass) = (server, secretKey, password);
            try
            {
                login = await model.AddAccount(c => c.Login(srv, sk, pass), r => (r.Account, sk, r.Unlock));
                password = "";
                busy = false;
                Go(Step.Hello);
            }
            catch (PlaintextException.KeyNeeded)
            {
                password = "";
                keySk = sk;
                model.KeyPage = model.Core.PendingKeyPage();
                busy = false;
                Show();
            }
            catch (Exception e) { errorText.Text = Text.SetupError(e); }
            finally { busy = false; go.IsEnabled = password.Length > 0; }
        }
        return Page("Enter your password", Text.AccountLabel(server, username), true,
            [pw, insecure ? Note("Without https, anyone on your network can see which server you use.") : null, errorText], go);
    }

    /// <summary>The Secret Key of a sign-in this step left waiting for the account's security key.</summary>
    string? keySk;
}

/// <summary>
/// A sign-in waiting for the account's security key: the server's page in the browser asks the key, then Continue
/// finishes here. Or a recovery code.
/// </summary>
sealed class KeyStep
{
    public readonly UIElement View;

    public KeyStep(Model model, Func<string?, Task> finish)
    {
        var code = "";
        var errorText = new TextBlock { Foreground = Ui.P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        Button go = null!;
        go = Ui.Primary("Continue", async () =>
        {
            go.IsEnabled = false;
            errorText.Text = "";
            try
            {
                await finish(code.Trim().Length == 0 ? null : code.Trim());
                model.KeyPage = null;
            }
            catch (Exception e) { errorText.Text = Text.Error(e); }
            finally { go.IsEnabled = true; }
        });
        View = Ui.Col(12,
            Ui.T("This account needs your security key to sign in on this device.", 16),
            Ui.Secondary("Approve with my security key", async () =>
            {
                if (Uri.TryCreate(model.KeyPage, UriKind.Absolute, out var page) && page.Scheme is "https" or "http")
                {
                    model.Approving = true; // the browser comes to the front: "lock immediately" waits for the approval
                    if (!await Windows.System.Launcher.LaunchUriAsync(page)) model.Approving = false;
                }
            }),
            Ui.Muted("That opens a page on your server in the browser, which asks your key: plug it in or touch it. Then come back here and continue. Only approve a sign-in you just started yourself. Because that page could be sent to you by someone else, this PC will ask for the key again at its next sign-in.", 12),
            Ui.Field("Or a recovery code", "", v => code = v, mono: true),
            errorText,
            Ui.Spread(Ui.Link("Cancel", model.CancelKeyStep).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left), go.Also(g => { g.HorizontalAlignment = HorizontalAlignment.Right; g.MinWidth = 120; })));
    }
}
