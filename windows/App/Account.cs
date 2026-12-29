using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using QRCoder;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Settings → an account, as Android's account screen: who it is, its plan, its team, Add a device (scanning the new
/// device's code, or showing this PC's), the Emergency Kit again, changing the password, its devices, its security keys
/// for signing in, everyone on the server for an admin (with Disable), signing out and deleting the account. A locked
/// account opens here with its password (and its security key, when it asks for one).
/// </summary>
sealed class AccountPage
{
    readonly Model model;
    readonly KnownAccount known;
    readonly Action close;
    readonly Border host = new();
    readonly PasswordBox pw;
    SessionData[]? sessions;
    UserData[]? users;
    string? sessionsError, usersError, error, code;
    bool busy;
    /// <summary>An unlock waiting for the account's security key, kept across redraws so the key is asked once.</summary>
    KeyStep? keyStep;
    int codeShown;
    /// <summary>Change password, kept while it's open so a sync redrawing the page doesn't clear what's typed.</summary>
    UIElement? changing;
    readonly TeamSection team;
    /// <summary>Verify, from Team: kept while it's open so a sync redrawing doesn't stop its camera.</summary>
    VerifyPage? verify;
    /// <summary>Add a device → Scan a code on the new device, kept as <see cref="verify"/> is.</summary>
    UIElement? pairing;
    QrInput? pairScan;
    readonly SigninKeysSection signinKeys;
    string shown = "";

    public AccountPage(Model model, KnownAccount known, Action close)
    {
        this.model = model;
        this.known = known;
        this.close = close;
        pw = Password(L("Password"), "", _ => { }, () => _ = Unlock());
        team = new TeamSection(model, known.Id, ShowVerify);
        signinKeys = new SigninKeysSection(model, known.Id) { SessionsEnded = () => _ = Load() };
        // Devices (and people) are read again whenever the page comes back on screen, after a failed read too.
        host.Loaded += (_, _) => { if (Info != null && (sessions != null || sessionsError != null)) _ = Load(); };
        Refresh();
    }

    public UIElement View => host;

    AccountInfo? Info => model.Account(known.Id);

    /// <summary>Drawn again only when what it shows changed, so a sync doesn't clear a typed password.</summary>
    public void Refresh()
    {
        if (model.KnownAccount(known.Id) == null) { close(); return; }
        if (verify != null) { verify.Refresh(); return; }
        if (pairing != null) { if (Info != null) return; ClosePairing(); }
        var info = Info;
        var now = $"{info != null}|{info?.Admin}|{info?.Fingerprint}|{info?.Plan}|{keyStep != null && model.KeyPage != null}|{busy}|{error}|{code}|{(sessions == null ? "" : string.Join(",", sessions.Select(x => x.Id)))}|{sessionsError}|{model.Running.Count(r => r.StartsWith("session/"))}|{(users == null ? "" : string.Join(",", users.Select(u => u.Username + (u.Disabled ? "-" : ""))))}|{usersError}|{model.Running.Count(r => r.StartsWith($"disable/{known.Id}/"))}|{model.Running.Contains("pair/" + known.Id)}";
        if (now == shown) return;
        var opened = info != null && !shown.StartsWith("True");
        shown = now;
        if (opened) _ = Load();
        Build();
    }

    async Task Load()
    {
        _ = team.Load();
        _ = signinKeys.Load();
        try { sessions = [.. await model.Call(c => c.Sessions(known.Id))]; sessionsError = null; }
        catch (Exception e) { sessionsError = Text.Error(e); }
        if (Info?.Admin == true)
        {
            try { users = [.. await model.Call(c => c.Users(known.Id))]; usersError = null; }
            catch (Exception e) { usersError = Text.Error(e); }
        }
        Refresh();
    }

    async Task Unlock()
    {
        if (pw.Password.Length == 0 || busy) return;
        busy = true;
        error = null;
        Refresh();
        try
        {
            await model.Unlock(known, pw.Password);
            pw.Password = "";
        }
        catch (PlaintextException.KeyNeeded) { keyStep = new KeyStep(model, model.FinishUnlock); pw.Password = ""; }
        catch (Exception e) { error = Text.Error(e); }
        finally { busy = false; Refresh(); }
    }

    void Build()
    {
        if (changing != null) { host.Child = changing; return; }
        if (verify != null) { host.Child = verify.View; return; }
        if (pairing != null) { host.Child = pairing; return; }
        var info = Info;
        var sk = model.Store.SecretKey(known.Id);
        var back = Icon(BackSymbol, L("Settings"), Leave);
        back.HorizontalAlignment = HorizontalAlignment.Left;
        var col = Col(12, back, Title(known.Username, 26), Muted(known.Host, 14));

        var who = Col(8,
            Col(2, Label(L("Username")), T(known.Username, 14, mono: true)),
            Col(2, Label(L("Server")), T(known.Server, 14, mono: true).Also(t => t.IsTextSelectionEnabled = true)));
        if (info != null)
        {
            who.Children.Add(Col(2, Label(L("Your fingerprint")), T(info.Fingerprint, 14, mono: true).Also(t => t.IsTextSelectionEnabled = true)));
            if (info.Admin) who.Children.Add(Muted(L("Server admin")));
        }
        col.Children.Add(Card(who, 14));

        if (info?.Plan is { } plan)
        {
            var p = Col(6, Col(2, Label(L("Plan")), T(Text.Plan(plan))));
            if (plan.Lapsed) p.Children.Add(Muted(L("This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait on this PC until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses."), 12));
            // Rust passes on only a Stripe page on Stripe's own host. Windows has no app store between us and paying.
            if (plan.Checkout is { } url && Uri.TryCreate(url, UriKind.Absolute, out var page) && page.Scheme == "https")
                p.Children.Add(new HyperlinkButton { Content = Lf("Subscribe at {host}", ("host", page.Host)), NavigateUri = page, Padding = new Thickness(0, 4, 0, 4) });
            // Rust passes on only Stripe's portal or a store's subscriptions page.
            if (plan.Manage is { } m && Uri.TryCreate(m, UriKind.Absolute, out var manage) && manage.Scheme == "https")
                p.Children.Add(new HyperlinkButton { Content = Lf("Manage subscription at {host}", ("host", manage.Host)), NavigateUri = manage, Padding = new Thickness(0, 4, 0, 4) });
            col.Children.Add(Card(p, 14));
        }

        if (info == null)
        {
            col.Children.Add(Label(L("Locked")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (keyStep != null && model.KeyPage != null) col.Children.Add(keyStep.View.Detach());
            else
            {
                keyStep = null;
                pw.Header = Header(Lf("Password for {name}", ("name", known.Username)));
                AutomationProperties.SetName(pw, Lf("Password for {name}", ("name", known.Username)));
                pw.IsEnabled = !busy;
                col.Children.Add(pw.Detach());
                if (ErrorNote(error) is { } e) col.Children.Add(e);
                col.Children.Add(Primary(busy ? L("Unlocking…") : L("Unlock"), () => _ = Unlock(), !busy).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; }));
            }
        }
        else
        {
            col.Children.Add(team.View.Detach());
            col.Children.Add(Label(L("Add a device")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            col.Children.Add(Muted(L("On the new device, choose Sign in, then Show a code to scan, and scan it here.")));
            col.Children.Add(Primary(L("Scan a code on the new device"), ShowPairing, sk != null && !model.Running.Contains("pair/" + known.Id))
                .Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 240; }));
            col.Children.Add(Muted(L("Or show this PC's code. On the new device, choose Scan your Emergency Kit or another device.")));
            col.Children.Add(Muted(L("That code holds your Secret Key, so only show it to your own devices.")));
            if (code != null)
            {
                col.Children.Add(QrImage(code, 240, L("Sign-in code")).Also(i => i.HorizontalAlignment = HorizontalAlignment.Left));
                col.Children.Add(T(L("Scan this only with the Plaintext app. It holds your Secret Key."), 13, semibold: true));
                col.Children.Add(Spread(Muted(L("It hides itself in a minute."), 12), Link(L("Hide it now"), () => { code = null; Refresh(); })));
            }
            else col.Children.Add(Secondary(L("Show the code"), ShowCode, sk != null).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));

            col.Children.Add(Label(L("Emergency Kit")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (sk == null) col.Children.Add(Note(Model.LostKey));
            else
            {
                col.Children.Add(Wrap(8,
                    Secondary(L("Save as PDF"), () => GiveKit(() => OnboardingScreen.SaveKitFile(model, sk, known.Server, known.Username)), icon: Symbol.Save),
                    Secondary(L("Print"), () => GiveKit(() => OnboardingScreen.PrintKit(model, sk, known.Server, known.Username)), icon: Symbol.Print),
                    Secondary(L("Copy as text"), () => GiveKit(() =>
                    {
                        model.Copy(Kit.AsText(sk, known.Server, known.Username), L("Emergency Kit"));
                        return Task.CompletedTask;
                    }), icon: Symbol.Copy)));
            }

            col.Children.Add(Label(L("Password")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            col.Children.Add(Secondary(L("Change password"), () => { changing = ChangePassword(); Build(); }, sk != null).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));

            col.Children.Add(Label(L("Devices")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (sessionsError != null) col.Children.Add(ErrorNote(sessionsError));
            else if (sessions == null) col.Children.Add(Skeleton("sessions/" + known.Id));
            else
            {
                var list = Col(0);
                // The session Windows Hello keeps is this PC's too: signing it out would quietly turn Windows Hello off.
                var hello = model.Store.HelloSessionId(known.Id);
                foreach (var s in sessions)
                {
                    var ending = model.Running.Contains("session/" + s.Id);
                    var here = s.Current || s.Id == hello;
                    var row = Spread(Col(0, T(s.Device, 15), Muted(s.Current ? L("This PC") : here ? L("This PC, for Windows Hello") : Lf("Since {date}", ("date", Text.Day(s.Created))), 12)).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
                        here ? null : new Button
                        {
                            Content = T(L("Sign out"), 14, P.Danger),
                            IsEnabled = !ending,
                            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                            BorderThickness = new Thickness(0),
                        }.Also(b =>
                        {
                            AutomationProperties.SetName(b, Lf("Sign out {device}", ("device", s.Device)));
                            b.Click += (_, _) => model.Act("session/" + s.Id, async () =>
                            {
                                await model.Call(c => c.EndSession(known.Id, s.Id));
                                await Load();
                            });
                        }));
                    row.MinHeight = 52;
                    list.Children.Add(row);
                }
                col.Children.Add(Card(list, 12));
            }

            col.Children.Add(Label(L("Share links")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            col.Children.Add(Muted(L("See the ones you made, and delete them")));
            col.Children.Add(Secondary(L("Your share links"), () => Dialogs.Run(model, () => ShareLinks.Show(model, host.XamlRoot, known.Id))).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));

            col.Children.Add(signinKeys.View.Detach());

            if (info.Admin) People(col, info);
        }

        var signOut = new Button
        {
            Content = T(L("Sign out of this account"), 14, P.Danger),
            Margin = new Thickness(0, 16, 0, 24),
            MinHeight = 40,
            CornerRadius = new CornerRadius(8),
        };
        signOut.Click += async (_, _) =>
        {
            if (await Confirm(host.XamlRoot, Lf("Sign out of {name}?", ("name", known.Name)), L("This PC forgets the account and its Secret Key. To use it here again, sign in with its Emergency Kit."), L("Sign out")))
                model.Act("signout/" + known.Id, () => model.SignOut(known.Id));
        };
        col.Children.Add(signOut);
        if (info != null)
        {
            signOut.Margin = new Thickness(0, 16, 0, 0);
            var delete = new Button { Content = T(L("Delete account"), 14, P.Danger), Margin = new Thickness(0, 4, 0, 24), MinHeight = 40, CornerRadius = new CornerRadius(8) };
            delete.Click += (_, _) =>
            {
                if (model.Store.SecretKey(known.Id) == null) model.Say(Model.LostKey);
                else Dialogs.Run(model, () => DeleteAccount(info.Plan));
            };
            col.Children.Add(delete);
        }
        AutomationProperties.SetName(col, known.Name);
        host.Child = Ui.Page(col, 640);
    }

    /// <summary>Everyone else on the server, as Android's People: an admin disables anyone but themselves.</summary>
    void People(StackPanel col, AccountInfo info)
    {
        col.Children.Add(Label(L("Everyone on this server")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        if (usersError != null) { col.Children.Add(ErrorNote(usersError)); return; }
        if (users == null) { col.Children.Add(Skeleton("users/" + info.Id)); return; }
        var others = users.Where(u => u.Username != info.Username).ToArray();
        if (others.Length == 0) { col.Children.Add(Muted(L("Nobody else has an account here yet."))); return; }
        var list = Col(0);
        foreach (var u in others)
        {
            var key = $"disable/{known.Id}/{u.Username}";
            var who = Col(0, T(u.Username, 15, u.Disabled ? P.Muted : null)).Also(c => c.VerticalAlignment = VerticalAlignment.Center);
            if (u.IsAgent) who.Children.Add(Muted(u.Owner is { } o ? Lf("Agent of {owner}", ("owner", o)) : L("Agent"), 12));
            if (u.Disabled) who.Children.Add(Muted(L("Disabled"), 12));
            Button Act(string label, string name, Microsoft.UI.Xaml.Media.Brush? color, Func<Task> run) => new Button
            {
                Content = T(label, 14, color),
                IsEnabled = !model.Running.Contains(key),
                Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                BorderThickness = new Thickness(0),
            }.Also(b => { AutomationProperties.SetName(b, name); b.Click += async (_, _) => await run(); });
            void Switch(bool on) => model.Act(key, async () =>
            {
                try
                {
                    await model.Call(c => { if (on) c.EnableUser(known.Id, u.Username); else c.DisableUser(known.Id, u.Username); });
                    if (on) model.Flash(Lf("{name} can sign in again.", ("name", u.Username)));
                }
                finally { await Load(); }
            });
            var row = Spread(who, u.Disabled
                ? Row(0,
                    Act(L("Enable"), Lf("Enable {name}", ("name", u.Username)), null, () => { Switch(true); return Task.CompletedTask; }),
                    Act(L("Delete"), Lf("Delete {name}", ("name", u.Username)), P.Danger, () =>
                    {
                        if (model.Store.SecretKey(known.Id) == null) model.Say(Model.LostKey);
                        else Dialogs.Run(model, () => DeleteUser(u));
                        return Task.CompletedTask;
                    }))
                : Act(L("Disable"), Lf("Disable {name}", ("name", u.Username)), P.Danger, async () =>
                {
                    if (await Confirm(host.XamlRoot, Lf("Disable {name}?", ("name", u.Username)),
                        u.IsAgent ? L("The agent can’t sign in any more. You can enable it again here, or delete it.")
                            : L("They can’t sign in or sync any more, on any device. You can enable them again here, or delete the account.") + "\n\n"
                                + L("This also ends a team they own and their Stripe subscription, and turns off their agents. Enabling them again doesn’t bring those back."),
                        L("Disable"))) Switch(false);
                }));
            row.MinHeight = 52;
            list.Children.Add(row);
        }
        col.Children.Add(Card(list, 12));
    }

    /// <summary>The admin deletes someone's disabled account for good (UI.md "People"), with the admin's own password.</summary>
    async Task DeleteUser(UserData u)
    {
        var error = SharingPage.ErrorText();
        var password = Password(L("Password"), "", _ => { });
        var body = Col(12,
            T(u.IsAgent ? Lf("This deletes the agent {name} for good, so its key never works again. Nobody can undo this.", ("name", u.Username))
                : Lf("This deletes {name}’s account for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults they share stay with the other members. Nobody can undo this or recover the data.", ("name", u.Username))),
            password,
            Muted(Lf("Enter your own password, the one for {name}, to confirm.", ("name", known.Username)), 12),
            error);
        body.MaxWidth = 440;
        var d = SharingPage.Sheet(host.XamlRoot, Lf("Delete {name}?", ("name", u.Username)), body, L("Delete"), error, async () =>
        {
            var pw = password.Password;
            var sk = model.Store.SecretKey(known.Id) ?? throw new UserError(Model.LostKey);
            await model.Call(c => c.DeleteUser(known.Id, u.Username, sk, pw));
            password.Password = "";
            model.Flash(Lf("Deleted {name}", ("name", u.Username)));
            _ = Load();
            return true;
        }, () => password.Password.Length > 0);
        password.PasswordChanged += (_, _) => d.IsPrimaryButtonEnabled = password.Password.Length > 0;
        password.Loaded += (_, _) => password.Focus(FocusState.Programmatic);
        await d.ShowAsync();
    }

    /// <summary>
    /// Delete the account for good (UI.md "Deleting the account"), as Android's dialog: what goes, the plan, the
    /// password. A refusal shows in the dialog with the server's reason.
    /// </summary>
    async Task DeleteAccount(PlanInfo? plan)
    {
        var error = SharingPage.ErrorText();
        var password = Password(L("Password"), "", _ => { });
        var limited = Muted(L("A shared vault that counts against your storage is deleted for everyone if none of the others has room for it, unless you created it, still own it and this PC can open it: then your account can't be deleted until one of them has room or you remove them."), 12)
            .Also(t => t.Visibility = Visibility.Collapsed);
        var body = Col(12,
            T(Lf("This deletes {account} for good, with its agents, inbox and share links, and every vault nobody else uses. Vaults you share stay with the other members. Nobody can undo this or recover the data.", ("account", known.Name))),
            plan == null ? null : T(DeletePlanText(plan.Billed)),
            limited,
            password,
            Muted(L("Enter this account's password to confirm."), 12),
            error);
        body.MaxWidth = 440;
        ContentDialog d = null!;
        d = SharingPage.Sheet(host.XamlRoot, L("Delete account"), body, L("Delete"), error, async () =>
        {
            var pw = password.Password;
            await model.DeleteAccount(known.Id, pw);
            password.Password = "";
            model.Flash(Lf("Deleted {name}", ("name", known.Name)));
            return true;
        }, () => password.Password.Length > 0);
        password.PasswordChanged += (_, _) => d.IsPrimaryButtonEnabled = password.Password.Length > 0;
        password.Loaded += (_, _) => password.Focus(FocusState.Programmatic);
        // Asked fresh, as the CLI does: where storage is limited, a shared vault may go with it.
        _ = Task.Run(async () =>
        {
            bool l;
            try { l = await model.Call(c => c.StorageLimited(known.Id)); } catch (Exception) { return; }
            if (l) host.DispatcherQueue.TryEnqueue(() => limited.Visibility = Visibility.Visible);
        });
        await d.ShowAsync();
    }

    /// <summary>Android's words: a store subscription isn't the server's to cancel.</summary>
    static string DeletePlanText(string? billed) => billed switch
    {
        "play" => L("Its plan ends with it, but its Google Play subscription doesn't: cancel it first under Manage subscription, or it keeps renewing."),
        "apple" => L("Its plan ends with it, but its App Store subscription doesn't: cancel it first under Manage subscription, or it keeps renewing."),
        _ => L("Its plan ends with it, and a subscription is cancelled right away. On Plaintext Cloud, the paid time it had left is refunded if you write to support@borodutch.com from the email address you paid with."),
    };

    /// <summary>
    /// Add a device the other way round (DESIGN "Signing in by showing a code"): the new device shows a code, this PC
    /// reads it, and once the person confirms who asks (and Windows Hello that it's them), sends it the username and
    /// Secret Key. It still needs the password.
    /// </summary>
    void ShowPairing()
    {
        pairScan = new QrInput(model, L("That isn't a code from a new device's sign-in screen."), Paired, Ffi.IsPairingCode, "plaintext:pair:…", L("Or paste its code"));
        var back = Icon(BackSymbol, known.Username, ClosePairing);
        back.HorizontalAlignment = HorizontalAlignment.Left;
        pairing = Ui.Page(Col(16, back, Title(L("Scan the new device’s code"), 26), Muted(known.Name, 14),
            Muted(L("On the new device, choose Sign in, then Show a code to scan. Hold it up to this PC's camera, open it on this screen, or choose a photo or screenshot of it.")),
            pairScan.View), 640);
        host.Child = pairing;
    }

    void ClosePairing()
    {
        if (pairScan != null) _ = pairScan.Stop();
        pairScan = null;
        pairing = null;
        shown = "";
        Refresh();
    }

    /// <summary>A new device's code: who asks, then sign it in. False (the scan goes on) when it's refused or declined.</summary>
    async Task<bool> Paired(string code)
    {
        PairingAsk ask;
        try { ask = await model.Call(c => c.PairingRequest(known.Id, code.Trim())); }
        catch (Exception e) { pairScan?.Error(Text.Error(e)); return false; }
        using (ask)
        {
            var device = ask.Device();
            var ip = ask.Ip();
            if (!await Confirm(host.XamlRoot, Lf("Sign in {device} as {name}?", ("device", device), ("name", known.Name)),
                L("Only do this for a code on a screen in front of you. Someone who shows you a code, on a call say, is trying to get into your account. That device gets your username and Secret Key, and still needs your password.") + (ip.Length > 0 ? " " + Lf("It asked from {ip}.", ("ip", ip)) : ""),
                L("Sign it in"), danger: false)) return false;
            var key = "pair/" + known.Id;
            if (!model.Running.Add(key)) return false;
            model.Notify();
            try
            {
                if (!await model.AnswerPairing(known.Id, ask)) return false;
            }
            catch (Exception e) { pairScan?.Error(Text.Error(e)); return false; }
            finally { model.Running.Remove(key); model.Notify(); }
            model.Flash(Lf("{device} is signing in: type your password there", ("device", device)));
        }
        ClosePairing();
        return true;
    }

    void ShowVerify(string username)
    {
        verify = new VerifyPage(model, known.Id, username, done: () =>
        {
            verify = null;
            shown = ""; // drawn and read again, the team with it
            Refresh();
        });
        host.Child = verify.View;
    }

    /// <summary>Back to Settings. An unlock waiting for the security key ends here, or a later sign-in could finish it.</summary>
    void Leave()
    {
        if (keyStep != null && model.KeyPage != null) model.CancelKeyStep();
        close();
    }

    /// <summary>The sign-in code, after Windows Hello; it hides itself after a minute, and with the page (a lock closes it).</summary>
    void ShowCode() => model.Act("devicecode/" + known.Id, async () =>
    {
        if (await model.DeviceCode(known.Id) is not { } c) return;
        code = c;
        _ = HideCode(++codeShown);
        Refresh();
    });

    /// <summary>The Emergency Kit once Windows Hello confirms it's the PC's owner (<see cref="Model.ConfirmKit"/>).</summary>
    void GiveKit(Func<Task> give) => model.Act("kit/" + known.Id, async () =>
    {
        if (await model.ConfirmKit()) await give();
    });

    async Task HideCode(int shown)
    {
        await Task.Delay(TimeSpan.FromMinutes(1));
        if (shown == codeShown) { code = null; Refresh(); }
    }

    /// <summary>A QR code on white (with its quiet zone), so it reads in the dark theme too.</summary>
    public static Image QrImage(string text, double size, string name)
    {
        using var data = Qr.Code(text);
        var png = new PngByteQRCode(data).GetGraphic(8);
        var bmp = new BitmapImage();
        bmp.SetSource(new MemoryStream(png).AsRandomAccessStream());
        var image = new Image { Source = bmp, Width = size, Height = size };
        AutomationProperties.SetName(image, name);
        return image;
    }

    UIElement ChangePassword()
    {
        string old = "", password = "";
        var working = false;
        var errorText = new TextBlock { Foreground = P.Danger, TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        Button go = null!, cancel = null!, back = null!;
        void Update()
        {
            go.IsEnabled = !working && old.Length > 0 && Ffi.PasswordStrength(password).Level >= 1;
            // Not left while it runs: its error would have nowhere to show.
            cancel.IsEnabled = back.IsEnabled = !working;
        }
        void Close() { if (!working) { changing = null; Build(); } }
        var current = Password(L("Current password"), "", v => { old = v; Update(); });
        go = Primary(L("Change password"), () => _ = Change(), false);
        async Task Change()
        {
            if (working) return;
            working = true;
            errorText.Text = "";
            Update();
            try
            {
                await model.ChangePassword(known.Id, old, password);
                model.Flash(L("Password changed"));
                // The login signup saved isn't edited along with it.
                model.Warn(L("If your Account vault has a login for this Plaintext account, update its password there too."));
                working = false;
                Close();
                // The server ended the other sessions.
                _ = Load();
            }
            catch (Exception e) { errorText.Text = Text.Error(e); }
            finally { working = false; Update(); }
        }
        cancel = Secondary(L("Cancel"), Close);
        back = Icon(BackSymbol, L("Back"), Close);
        back.HorizontalAlignment = HorizontalAlignment.Left;
        return Ui.Page(Col(16,
            back,
            Title(L("Change password"), 26),
            Muted(known.Name, 14),
            current,
            OnboardingScreen.NewPassword(model, () => host.XamlRoot, L("New password"), "", v => { password = v; Update(); }),
            Muted(L("Your other devices sign in again with the new password. Your Secret Key stays the same."), 12),
            errorText,
            Row(12, go.Also(b => b.MinWidth = 180), cancel.Also(b => b.MinWidth = 120))), 640);
    }
}
