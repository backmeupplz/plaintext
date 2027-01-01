using System.Runtime.InteropServices.WindowsRuntime;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.UI.Xaml.Printing;
using uniffi.plaintext_ffi;
using Windows.Data.Pdf;
using Windows.Graphics.Printing;
using Windows.Storage.Pickers;
using Windows.Storage.Streams;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Welcome → Server → Create account → Emergency Kit → Windows Hello, or Welcome → Server → username → a code this PC
/// shows for a signed-in phone to scan, the sign-in code (scanned) or the Secret Key (typed) → password. Also Settings → Add account, and with <c>signIn</c> the lock screen's sign-in, which starts at Server and
/// leads to signing in, with creating an account as the secondary choice there. It holds the password only while typed.
/// </summary>
sealed class OnboardingScreen : IScreen
{
    enum Step { Welcome, Server, Create, Kit, Hello, Username, ShowCode, Scan, SecretKey, Password }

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
    /// <summary>Saving the new account's login in its Account vault: whether the kit got attached, or the failure.</summary>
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
        // The camera goes off with the screen (a lock, Settings closing), and comes back only when asked.
        view.Unloaded += (_, _) => _ = StopCamera();
        // Back on screen after the code's wait stopped (it does while off screen): a new code.
        view.Loaded += (_, _) => { if (pairStopped && step == Step.ShowCode) _ = Pair(); };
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

    void Show()
    {
        if (step != Step.Scan && camera != null) _ = StopCamera();
        // Leaving the step stops waiting for the phone.
        if (step != Step.ShowCode) pairing++;
        view.Child = Draw();
    }

    UIElement Draw() => step switch
    {
        Step.Welcome => Welcome(),
        Step.Server => ServerStep(),
        Step.Create => CreateStep(),
        Step.Kit => KitStep(),
        Step.Hello => HelloStep(),
        Step.Username => UsernameStep(),
        Step.ShowCode => ShowCodeStep(),
        Step.Scan => ScanStep(),
        Step.SecretKey => SecretKeyStep(),
        _ => PasswordStep(),
    };

    /// <summary>A step: back, title, subtitle, its fields, then its actions.</summary>
    UIElement Page(string title, string subtitle, bool canGoBack, UIElement?[] body, params UIElement?[] actions)
    {
        var col = Col(16);
        if (canGoBack)
        {
            var back = Icon(Ui.BackSymbol, L("Back"), Back);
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
            T(adding ? L("Add an account on any server: your family’s, your work’s, or Plaintext Cloud.")
                : L("Your passwords, encrypted on your devices with post-quantum cryptography. Even a breached server sees them only as ciphertext."),
                17, P.Muted).Also(t => t.TextAlignment = TextAlignment.Center),
            Col(12,
                Primary(L("Create account"), () => { create = true; Go(Step.Server); }),
                Secondary(L("Sign in"), () => { create = false; Go(Step.Server); })).Also(c => c.Margin = new Thickness(0, 24, 0, 0)),
            onClose == null ? null : Link(L("Cancel"), onClose),
            adding ? null : FeedbackLink(model));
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
            insecureNote.Content = insecure ? Note(L("Without https, anyone on your network can see which server you use.")) : null;
        }
        var address = Field(L("Server address"), custom, v => { custom = v; errorText.Text = ""; Update(); }, "vault.example.com", mono: true);
        AutomationProperties.SetHelpText(address, L("A domain, an IP address or a Tailscale name, with a port if it needs one."));
        OnEnter(address, () => Next(!signIn && create));
        var addressBox = Col(6, address, Muted(L("A domain, an IP address or a Tailscale name, with a port if it needs one."), 12), insecureNote);
        if (recents.Count > 0)
        {
            addressBox.Children.Add(Label(L("Recent")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            foreach (var r in recents) addressBox.Children.Add(new HyperlinkButton { Content = T(r, 13, P.Accent, mono: true) }.Also(h => h.Click += (_, _) => address.Text = r));
        }
        addressBox.Visibility = useCloud ? Visibility.Collapsed : Visibility.Visible;
        cont = Primary(L("Continue"), () => Next(!signIn && create), useCloud || custom.Trim().Length > 0);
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
        var cloudChoice = Choice(useCloud, L("Plaintext Cloud"), L("We run the server, so there’s nothing to set up. Your vaults reach it already encrypted, and neither we nor anyone who breaks in can read them."), "\uE753");
        var ownChoice = Choice(!useCloud, L("My own server"), L("The Plaintext server you or your family run. Your vaults reach it already encrypted too, so nobody who breaks in can read them."), "\uE968");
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
                    slow.Children.Add(Spread(Muted(Lf("Still connecting to {server}…", ("server", Text.Host(a.Url))), 12), Link(L("Stop waiting"), () => { attempt++; busy = false; slow.Children.Clear(); Update(); })));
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
            signIn ? L("Sign in to your account") : L("Where are your vaults?"),
            signIn ? L("Start with the server your account is on. Your Emergency Kit names it.")
                : L("Pick the server that keeps your encrypted vaults. You can add accounts on other servers later."),
            true,
            [cloudChoice, ownChoice, addressBox, errorText],
            cont,
            signIn ? Link(L("Create a new account instead"), () => Next(true)) : null,
            slow);
    }

    UIElement CreateStep()
    {
        var first = info?.First == true;
        var setup = info?.Setup == true;
        var needsInvite = info?.Open == false && !first;
        var errorText = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        Button? go = null;
        bool Ready() => Ffi.ValidUsername(username.ToLowerInvariant()) && Ffi.PasswordStrength(password).Level >= 1
            && (!needsInvite || setup || invite.Trim().Length > 0) && (!setup || invite.Trim().Length > 0);
        void Update() { if (go != null) go.IsEnabled = Ready() && !busy; }

        var user = Field(L("Username"), username, v => { username = v.ToLowerInvariant(); Update(); }, "alex");
        user.CharacterCasing = CharacterCasing.Lower;
        var body = new List<UIElement?>
        {
            Col(6, user, Muted(L("Lowercase letters, digits, dots, dashes or underscores. People share vaults with you by this name."), 12)),
            Col(8, NewPassword(model, () => view.XamlRoot, L("Password"), password, v => { password = v; Update(); }), Muted(L("Not sure? The wand next to the eye suggests one that’s easy to remember."), 12)),
        };
        if (setup)
        {
            body.Add(Col(6, Field(L("Setup code"), invite, v => { invite = v; Update(); }, mono: true), Muted(L("The code the person who runs this server set, so nobody else can claim it first."), 12)));
        }
        else if (needsInvite)
        {
            body.Add(Col(6, Field(L("Invite code"), invite, v => { invite = v; Update(); }, L("Paste the invite code"), mono: true), Muted(L("From the person who invited you. It also confirms who they are."), 12)));
        }
        if (first) body.Add(Note(L("Nobody has an account on this server yet, so yours becomes its admin."), warn: false));
        body.Add(errorText);

        go = Primary(L("Create account"), () => _ = Create(), Ready());
        async Task Create()
        {
            if (busy || !Ready()) return;
            busy = true;
            errorText.Text = "";
            Ui.Busy(go!, L("Creating"), DateTime.UtcNow);
            var (srv, user, pass, code) = (server, username.ToLowerInvariant().Trim(), password, first && !setup ? "" : invite.Trim()); // a fresh server has no inviters
            try
            {
                var r = await model.AddAccount(c => c.Signup(srv, user, pass, code.Length == 0 ? null : code), r => (r.Account, r.SecretKey, r.Unlock));
                signup = r;
                // Best effort, with the password still at hand: signup has succeeded either way, and the kit shows meanwhile.
                if (r.Unlock == null) accountLogin = (false, new UserError(L("Not signed in")));
                else _ = SaveLogin(r, pass);
                password = "";
                busy = false;
                Go(Step.Kit);
            }
            catch (Exception e) { errorText.Text = Text.SetupError(e); }
            finally { busy = false; Ui.Unbusy(go!); Update(); }
        }
        Update();
        return Page(L("Create your account"), Lf("on {host}", ("host", Text.Host(server))), true, [.. body], go);
    }

    /// <summary>A new password: the field with its eye and the generator's wand, and the strength meter under it.</summary>
    public static UIElement NewPassword(Model model, Func<XamlRoot> root, string header, string value, Action<string> changed)
    {
        var password = value;
        var meter = new ContentControl { HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = Strength(value) };
        var pw = new TextBox { Header = Header(header), Text = value, PlaceholderText = L("A long, memorable password"), FontFamily = Mono, CornerRadius = new CornerRadius(8) };
        var hidden = new PasswordBox { Header = Header(header), Password = value, PlaceholderText = L("A long, memorable password"), FontFamily = Mono, CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(pw, header);
        AutomationProperties.SetName(hidden, header);
        var revealed = false;
        var pwHost = new ContentControl { Content = hidden, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        void Set(string v)
        {
            if (v == password) return;
            password = v;
            if (pw.Text != v) pw.Text = v;
            if (hidden.Password != v) hidden.Password = v;
            meter.Content = Strength(v);
            changed(v);
        }
        pw.TextChanged += (_, _) => Set(pw.Text);
        hidden.PasswordChanged += (_, _) => Set(hidden.Password);
        Button eye = null!;
        void Reveal(bool on)
        {
            revealed = on;
            pwHost.Content = on ? pw : hidden;
            AutomationProperties.SetName(eye, on ? L("Hide password") : L("Show password"));
            ToolTipService.SetToolTip(eye, on ? L("Hide password") : L("Show password"));
        }
        eye = Icon(Symbol.View, L("Show password"), () => Reveal(!revealed));
        var wand = Icon(Symbol.Edit, L("Generate a password"), async () =>
        {
            if (await GeneratorDialog.Show(root(), model, GenScope.Account) is string g)
            {
                Set(g);
                Reveal(true);
            }
        }, P.Accent);
        wand.Content = Glyph("\uE945", 16, P.Accent); // the wand
        eye.VerticalAlignment = wand.VerticalAlignment = VerticalAlignment.Bottom;
        return Col(8, Spread(pwHost, eye, wand), meter);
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
            if (!model.Locked && step != Step.Kit) model.Say(L("Plaintext couldn't save a login for this account in your Account vault. You can add it yourself."));
        }
        if (step == Step.Kit) Show();
    }

    UIElement KitStep()
    {
        var r = signup!;
        var body = new List<UIElement?>
        {
            Col(6, Label(L("Secret Key")), Card(T(r.SecretKey, 24, mono: true, semibold: true).Also(t =>
            {
                AutomationProperties.SetName(t, Lf("Secret Key {key}", ("key", string.Join(" ", r.SecretKey.ToCharArray()))));
            }), 16).Also(c => c.Background = P.Code)),
            Col(2, Label(L("Server")), T(r.Account.Server, 14, mono: true)),
            Col(2, Label(L("Username")), T(r.Account.Username, 14, mono: true)),
            r.Warning == null ? null : Note(Lookup(r.Warning)),
        };
        if (accountLogin is var (attached, err))
        {
            body.Add(err == null
                ? Note(attached
                    ? L("Your password and Secret Key are also in a login in your Account vault, with this kit attached. Keep the kit outside the vault too: a copy inside can’t open it.")
                    : L("Your password and Secret Key are also in a login in your Account vault, but the kit couldn’t be attached to it. Keep the kit outside the vault too: a copy inside can’t open it."), warn: false)
                : Note(L("Plaintext couldn’t save a login for this account in your Account vault. Save the kit as usual; you can add the login yourself later.")));
        }
        var buttons = new Grid { ColumnSpacing = 12 };
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        var save = Secondary(L("Save as PDF"), () => _ = SaveKit(r.SecretKey, r.Account.Server, r.Account.Username), icon: Symbol.Save);
        var print = Secondary(L("Print"), async () =>
        {
            if (!await PrintKit(model, r.SecretKey, r.Account.Server, r.Account.Username)) return;
            kitSaved = true;
            Show();
        }, icon: Symbol.Print);
        var copy = Secondary(L("Copy as text"), () =>
        {
            model.Copy(Kit.AsText(r.SecretKey, r.Account.Server, r.Account.Username), L("Emergency Kit"));
            kitSaved = true;
            Show();
        }, icon: Symbol.Copy);
        Grid.SetColumn(print, 1);
        Grid.SetColumn(copy, 2);
        buttons.Children.Add(save);
        buttons.Children.Add(print);
        buttons.Children.Add(copy);
        return Page(
            L("Save your Emergency Kit"),
            L("Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server, so keep this kit somewhere safe."),
            false, [.. body],
            buttons,
            Primary(L("I’ve saved it"), () => Go(Step.Hello), kitSaved),
            kitSaved ? null : Muted(L("Save, print or copy the kit first."), 12).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center));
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
        finally { Files.Returned(model); }
        if (file == null) return false;
        try
        {
            var pdf = Kit.Pdf(sk, srv, user);
            await File.WriteAllBytesAsync(file.Path, pdf);
            model.Flash(L("Emergency Kit saved"));
            return true;
        }
        catch (Exception)
        {
            model.Say(L("Couldn't save the Emergency Kit there. Try another place."));
            return false;
        }
    }

    /// <summary>
    /// Windows' Print dialog for the kit: the same page as its PDF, drawn by Windows' own PDF renderer in memory (no file
    /// in between). True once it went to the printer.
    /// </summary>
    public static async Task<bool> PrintKit(Model model, string sk, string srv, string user)
    {
        if (printing) return false; // one Print dialog at a time
        printing = true;
        try { return await Print(model, sk, srv, user); }
        finally { printing = false; }
    }

    static bool printing;

    static async Task<bool> Print(Model model, string sk, string srv, string user)
    {
        var hwnd = MainWindow.Instance.Hwnd;
        var image = new Image { Stretch = Microsoft.UI.Xaml.Media.Stretch.Uniform };
        try
        {
            using var pdf = new InMemoryRandomAccessStream();
            await pdf.WriteAsync(Kit.Pdf(sk, srv, user).AsBuffer());
            pdf.Seek(0);
            var doc = await PdfDocument.LoadFromStreamAsync(pdf);
            using var page = doc.GetPage(0);
            using var png = new InMemoryRandomAccessStream();
            await page.RenderToStreamAsync(png, new PdfPageRenderOptions { DestinationWidth = 2550 }); // 300 dpi on Letter
            png.Seek(0);
            var bmp = new BitmapImage();
            await bmp.SetSourceAsync(png);
            image.Source = bmp;
        }
        catch (Exception)
        {
            model.Say(L("Couldn't print the Emergency Kit. Save it as PDF and print that instead."));
            return false;
        }
        var sheet = new Grid { Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.White), Children = { image } };
        var job = new PrintDocument();
        var source = job.DocumentSource;
        job.Paginate += (_, e) =>
        {
            // The whole page, inside what the printer can reach, on whatever paper it has.
            var d = e.PrintTaskOptions.GetPageDescription(0);
            sheet.Width = d.PageSize.Width;
            sheet.Height = d.PageSize.Height;
            var r = d.ImageableRect;
            image.Margin = new Thickness(r.Left, r.Top, Math.Max(0, d.PageSize.Width - r.Right), Math.Max(0, d.PageSize.Height - r.Bottom));
            job.SetPreviewPageCount(1, PreviewPageCountType.Final);
        };
        job.GetPreviewPage += (_, e) => job.SetPreviewPage(e.PageNumber, sheet);
        job.AddPages += (_, _) => { job.AddPage(sheet); job.AddPagesComplete(); };
        var done = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        void Requested(PrintManager _, PrintTaskRequestedEventArgs e)
        {
            var task = e.Request.CreatePrintTask("Plaintext Emergency Kit", r => r.SetSource(source));
            task.Completed += (_, c) => done.TrySetResult(c.Completion == PrintTaskCompletion.Submitted);
        }
        PrintManager? manager = null;
        // The dialog takes the focus: "lock immediately" waits for it.
        model.External = true;
        try
        {
            manager = PrintManagerInterop.GetForWindow(hwnd);
            manager.PrintTaskRequested += Requested;
            if (!await PrintManagerInterop.ShowPrintUIForWindowAsync(hwnd)) return false;
            return await done.Task;
        }
        catch (Exception)
        {
            model.Say(L("Windows couldn't open its Print dialog. Save the Emergency Kit as PDF and print that instead."));
            return false;
        }
        finally
        {
            if (manager != null) manager.PrintTaskRequested -= Requested;
            model.External = false;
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
            L("Unlock with Windows Hello"),
            available
                ? L("Open Plaintext with your face, fingerprint or PIN instead of typing your password each time. This doesn't store your password; the key that opens your vaults stays in this PC's security chip.")
                : L("This PC has no Windows Hello set up, so you'll type your password to unlock. You can turn it on later in Settings → Security once Windows Hello is set up in Windows Settings."),
            false, [icon],
            available ? Primary(running ? L("Turning on Windows Hello…") : L("Turn on Windows Hello"), () => Done(true), !running) : null,
            Secondary(available ? L("Not now") : L("Continue"), () => Done(false), !running));
    }

    UIElement UsernameStep()
    {
        Button typed = null!;
        var user = Field(L("Username"), username, v => { username = v.ToLowerInvariant(); typed.IsEnabled = Ffi.ValidUsername(username); }, "alex");
        user.CharacterCasing = CharacterCasing.Lower;
        typed = Secondary(L("Enter Secret Key"), () => { if (Ffi.ValidUsername(username)) Go(Step.SecretKey); }, Ffi.ValidUsername(username));
        OnEnter(user, () => { if (Ffi.ValidUsername(username)) Go(Step.SecretKey); });
        return Page(L("Sign in"),
            L("Swap codes with a device that's already signed in, or scan the code on your Emergency Kit.\n\nNo other device with you? Type the Secret Key from your kit. With your password, that's all a new device needs."),
            true, [user],
            Primary(L("Show a code to scan"), () => { Go(Step.ShowCode); _ = Pair(); }),
            Secondary(L("Scan your Emergency Kit or another device"), () => Go(Step.Scan)),
            typed);
    }

    /// <summary>The code on screen while a phone may scan it, or why there's none.</summary>
    string? pairCode, pairError;
    /// <summary>Bumped by each new code and by leaving the step: an older code's wait still runs out, and its answer is dropped.</summary>
    int pairing;
    /// <summary>The wait stopped because the screen was gone (a lock, Settings switching panes): showing it again starts a new code.</summary>
    bool pairStopped;

    /// <summary>
    /// The other way round: this PC shows a code, and a signed-in phone scans it and sends the username and Secret Key,
    /// sealed to this PC (DESIGN "Signing in by showing a code"). Each wait gives up after about 20 seconds, so it asks
    /// again until the answer comes, the code expires (five minutes) or the step is left.
    /// </summary>
    async Task Pair()
    {
        var mine = ++pairing;
        pairStopped = false;
        pairCode = pairError = null;
        Show();
        var srv = server;
        try
        {
            using var p = await model.Call(c => c.StartPairing(srv));
            if (mine != pairing) return;
            pairCode = p.Code();
            Show();
            while (true)
            {
                var d = await model.Call(_ => p.Wait());
                if (mine != pairing) return;
                // Off screen (moved between panes, or closed by a lock): an answer goes nowhere, and a code
                // that stays on screen keeps waiting. Checked here, not on Unloaded, which can come after Loaded.
                if (!view.IsLoaded) { pairStopped = true; return; }
                if (d == null) continue;
                username = d.Username;
                secretKey = d.SecretKey;
                // Back from the password leads to the username, as after scanning a code.
                step = path[^1];
                path.RemoveAt(path.Count - 1);
                Go(Step.Password);
                return;
            }
        }
        catch (Exception e)
        {
            if (mine != pairing) return;
            pairCode = null;
            pairError = Text.SetupError(e);
            Show();
        }
    }

    UIElement ShowCodeStep()
    {
        var body = new List<UIElement?>();
        if (pairCode != null) body.Add(AccountPage.QrImage(pairCode, 260, L("Sign-in code for your phone")).Also(i => i.HorizontalAlignment = HorizontalAlignment.Center));
        if (pairError == null)
        {
            var status = Muted(pairCode == null ? L("Opening a code…") : L("Waiting for your phone…"), 14);
            AutomationProperties.SetLiveSetting(status, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
            body.Add(Row(6, status, Dots()).Also(r => r.HorizontalAlignment = HorizontalAlignment.Center));
        }
        else body.Add(ErrorNote(pairError));
        return Page(L("Scan this code with your phone"),
            L("On a phone or tablet that’s signed in to this account, open Settings, choose the account, then Add a device → Scan a code on the new device. Your password stays here: you’ll type it next."),
            true, [.. body],
            pairError == null ? null : Primary(L("Refresh the code"), () => _ = Pair()).Also(b => b.Loaded += (_, _) => b.Focus(FocusState.Programmatic)));
    }

    QrCamera? camera;
    string pasted = "";
    /// <summary>The Scan step's error line on screen now: the camera reports to it, though it started on an earlier one.</summary>
    TextBlock scanError = new();
    bool scanning;

    async Task StopCamera()
    {
        var c = camera;
        camera = null;
        if (c == null) return;
        MainWindow.Instance.Away -= CameraAway;
        await c.Stop();
        if (step == Step.Scan) Show();
    }

    void CameraAway() => _ = StopCamera();

    /// <summary>The sign-in code, from the webcam, the screen, an image, or pasted. It holds the server, username and Secret Key.</summary>
    UIElement ScanStep()
    {
        var errorText = scanError = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        AutomationProperties.SetLiveSetting(errorText, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        bool Use(string code)
        {
            if (step != Step.Scan) return false;
            if (Ffi.ParseDeviceCode(code.Trim()) is not { } d) { scanError.Text = L("That isn't a Plaintext sign-in code."); return false; }
            try { server = Ffi.ServerAddress(d.Server).Url; }
            catch (Exception e) { scanError.Text = Text.Error(e); return false; }
            username = d.Username;
            secretKey = d.SecretKey;
            pasted = "";
            _ = StopCamera();
            // Back from the password leads to the username, as after typing the key.
            step = path[^1];
            path.RemoveAt(path.Count - 1);
            Go(Step.Password);
            return true;
        }
        // scanError, not errorText: the step can be drawn again (the camera stopping) while a scan runs.
        async Task Try(Func<Task<string?>> read, string none, string failed)
        {
            if (scanning) return; // one screen capture or picker at a time
            scanning = true;
            scanError.Text = "";
            string? code;
            try { code = await read(); }
            catch (Exception) { scanError.Text = failed; return; }
            finally { scanning = false; }
            if (code == null) scanError.Text = none;
            else if (code.Length > 0) Use(code); // "": the picker was cancelled
        }

        var preview = new Border { CornerRadius = new CornerRadius(12), Background = P.Code, Height = 280, Visibility = Visibility.Collapsed };
        if (camera != null) { preview.Child = camera.Preview.Detach(); preview.Visibility = Visibility.Visible; }
        Button cam = null!;
        cam = Secondary(camera == null ? L("Use the camera") : L("Turn the camera off"), async () =>
        {
            if (camera != null) { await StopCamera(); return; }
            cam.IsEnabled = false;
            errorText.Text = "";
            QrCamera c;
            try { c = await QrCamera.Start(code => Use(code)); }
            catch (Exception e) { errorText.Text = Text.Error(e); cam.IsEnabled = true; return; }
            // Left the step meanwhile, or another start won.
            if (step != Step.Scan || !view.IsLoaded || camera != null || MainWindow.Instance.OutOfSight) { await c.Stop(); return; }
            camera = c;
            MainWindow.Instance.Away += CameraAway;
            Show();
        }, icon: Symbol.Camera);
        var screen = Secondary(L("Scan the screen"), () => _ = Try(() => Scan.FromScreen(MainWindow.Instance.Hwnd),
            L("There's no QR code on the screen. Open the code on this screen, then try again."),
            L("Plaintext couldn't look at the screen. Choose an image of the code instead.")), icon: Symbol.FullScreen);
        var image = Secondary(L("Choose an image"), () => _ = Try(async () =>
        {
            var picker = new FileOpenPicker { SuggestedStartLocation = PickerLocationId.PicturesLibrary, ViewMode = PickerViewMode.Thumbnail };
            foreach (var t in new[] { ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".tif", ".tiff", ".heic", ".webp" }) picker.FileTypeFilter.Add(t);
            WinRT.Interop.InitializeWithWindow.Initialize(picker, MainWindow.Instance.Hwnd);
            model.External = true;
            Windows.Storage.StorageFile? file;
            try { file = await picker.PickSingleFileAsync(); }
            finally { Files.Returned(model); }
            return file == null ? "" : await Scan.FromFile(file);
        }, L("There's no QR code in that image."), L("Plaintext can't read that image. Choose a PNG or JPEG of the code.")), icon: Symbol.Pictures);
        Button go = null!;
        var paste = Field(L("Or paste the code"), pasted, v => { pasted = v; go.IsEnabled = v.Trim().Length > 0; }, "plaintext:device:…", mono: true);
        OnEnter(paste, () => Use(pasted));
        go = Primary(L("Use this code"), () => Use(pasted), pasted.Trim().Length > 0);
        return Page(L("Scan a sign-in code"),
            L("Use the code on your Emergency Kit, or the one under Settings → Add a device on a device where you're already signed in. Hold it up to this PC's camera, open it on this screen, or choose a photo or screenshot of it."),
            true, [preview, Col(10, cam, screen, image), paste, errorText], go);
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
        var field = Field(L("Secret Key"), secretKey, v => { secretKey = v; next.IsEnabled = v.Length >= 10; }, "A1-XXXXXXX-…", mono: true);
        OnEnter(field, Next);
        next = Primary(L("Continue"), Next, secretKey.Length >= 10);
        return Page(L("Enter your Secret Key"), L("It's on your Emergency Kit and starts with A1. Dashes and capitals don't matter."), true, [field, errorText], next);
    }

    UIElement PasswordStep()
    {
        var errorText = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        bool insecure;
        try { insecure = Ffi.ServerAddress(server).Insecure; } catch (PlaintextException) { insecure = false; }
        if (model.KeyPage != null && keySk != null)
        {
            var sk = keySk;
            keyStep ??= new KeyStep(model, async how =>
            {
                login = await model.AddAccount(how, r => (r.Account, sk, r.Unlock));
                Go(Step.Hello);
            });
            return Page(L("Enter your password"), Text.AccountLabel(server, username), false, [keyStep.View.Detach()]);
        }
        Button go = null!;
        var pw = Password(L("Password"), password, v => { password = v; go.IsEnabled = v.Length > 0 && !busy; }, () => _ = SignIn());
        go = Primary(L("Sign in"), () => _ = SignIn(), password.Length > 0);
        async Task SignIn()
        {
            if (password.Length == 0 || busy) return;
            busy = true;
            Ui.Busy(go, L("Signing in"), DateTime.UtcNow);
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
                keyStep = null;
                model.KeyPage = model.Core.PendingKeyPage();
                model.KeyDirectOnly = model.Core.PendingDirectOnly();
                busy = false;
                Show();
            }
            catch (Exception e) { errorText.Text = Text.SetupError(e); }
            finally { busy = false; Ui.Unbusy(go); go.IsEnabled = password.Length > 0; }
        }
        return Page(L("Enter your password"), Text.AccountLabel(server, username), true,
            [pw, insecure ? Note(L("Without https, anyone on your network can see which server you use.")) : null, errorText], go);
    }

    /// <summary>The Secret Key of a sign-in this step left waiting for the account's security key, and that step.</summary>
    string? keySk;
    KeyStep? keyStep;
}

/// <summary>
/// A sign-in waiting for the account's security key: this PC asks the key itself right away, through Windows' own prompt
/// (which asks for its PIN when it needs one), as the CLI does. Or the server's page in the browser asks it, then Continue
/// finishes here, unless the account refuses the page. Or a recovery code. Kept across redraws, so it asks only once.
/// </summary>
sealed class KeyStep
{
    public readonly UIElement View;

    public KeyStep(Model model, Func<Func<PlaintextApp, LoginResult>, Task> finish)
    {
        var code = "";
        // The account refuses the approval page: only the key or a recovery code finishes the sign-in here.
        var direct = model.KeyDirectOnly;
        // None of the account's keys was added for this address: the key can't answer here, so it isn't asked.
        string? cantAsk = null;
        try { model.Core.PendingKeyRequest(); } catch (PlaintextException e) { cantAsk = Text.Error(e); }
        var busy = false;
        var errorText = new TextBlock { Foreground = Ui.P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13, Text = cantAsk ?? "" };
        Button go = null!, useKey = null!;
        // Not while the server answers: a cancelled sign-in would still finish.
        var cancel = Ui.Link(L("Cancel"), model.CancelKeyStep).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left);
        bool Ready() => !busy && (!direct || code.Trim().Length > 0);
        void Busy(bool b) { busy = b; go.IsEnabled = Ready(); useKey.IsEnabled = cancel.IsEnabled = !b; }
        async Task Finish(Func<Task<Func<PlaintextApp, LoginResult>>> how)
        {
            if (busy) return;
            Busy(true);
            errorText.Text = "";
            var page = model.KeyPage;
            try
            {
                var h = await how();
                // Cancelled while Windows' prompt was up, or another sign-in waits now: this one is gone.
                if (page == null || model.KeyPage != page) return;
                await finish(h);
                // Not another sign-in's that waits by now.
                if (model.KeyPage == page) model.KeyPage = null;
            }
            catch (Exception e) { errorText.Text = Text.Error(e); }
            finally { Busy(false); }
        }
        void Ask() => _ = Finish(() => model.AskKey(new WindowsSecurityKey(MainWindow.Instance.Hwnd, model)));
        useKey = Ui.Primary(L("Use my security key"), Ask);
        go = Ui.Secondary(L("Continue"), () =>
        {
            var c = code.Trim().Length == 0 ? null : code.Trim();
            _ = Finish(() => Task.FromResult<Func<PlaintextApp, LoginResult>>(app => app.FinishLogin(c)));
        });
        go.IsEnabled = Ready();
        var field = Ui.Field(direct ? L("Recovery code") : L("Or a recovery code"), "", v => { code = v; go.IsEnabled = Ready(); }, mono: true);
        View = Ui.Col(12,
            Ui.T(L("This account needs your security key to sign in on this device."), 16),
            cantAsk == null ? Ui.Col(12, useKey, Ui.Muted(L("Plug it in or hold it to the reader, and touch it when it blinks. Windows asks for its PIN if it needs one."), 12)) : null,
            errorText,
            direct
                ? (UIElement)Ui.Muted(L("This account refuses sign-ins approved on your server's page, so only your key or one of your recovery codes signs in here."), 12)
                : Ui.Col(12,
                    Ui.Secondary(L("Approve on my server’s page instead"), async () =>
                    {
                        if (Uri.TryCreate(model.KeyPage, UriKind.Absolute, out var page) && page.Scheme is "https" or "http")
                        {
                            model.Approving = true; // the browser comes to the front: "lock immediately" waits for the approval
                            if (!await Windows.System.Launcher.LaunchUriAsync(page)) model.Approving = false;
                        }
                    }),
                    Ui.Muted(L("That opens a page on your server in the browser, which asks your key. Then come back here and continue. Only approve a sign-in you just started yourself. Because that page could be sent to you by someone else, this PC will ask for the key again at its next sign-in."), 12)),
            field,
            Ui.Spread(cancel, go.Also(g => { g.HorizontalAlignment = HorizontalAlignment.Right; g.MinWidth = 120; })));
        // Asked right away: the key is usually plugged in already.
        if (cantAsk == null) useKey.DispatcherQueue.TryEnqueue(Ask);
    }
}
