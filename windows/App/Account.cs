using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using QRCoder;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Settings → an account, as Android's account screen: who it is, its plan, its team, Add a device, the Emergency Kit again,
/// changing the password, its devices, everyone on the server for an admin (with Disable), and signing out. A locked account opens here with its password (and its security
/// key, when it asks for one).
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
    bool busy, keyStep;
    int codeShown;
    /// <summary>Change password, kept while it's open so a sync redrawing the page doesn't clear what's typed.</summary>
    UIElement? changing;
    readonly TeamSection team;
    /// <summary>Verify, from Team: kept while it's open so a sync redrawing doesn't stop its camera.</summary>
    VerifyPage? verify;
    string shown = "";

    public AccountPage(Model model, KnownAccount known, Action close)
    {
        this.model = model;
        this.known = known;
        this.close = close;
        pw = Password("Password", "", _ => { }, () => _ = Unlock());
        team = new TeamSection(model, known.Id, ShowVerify);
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
        var info = Info;
        var now = $"{info != null}|{info?.Admin}|{info?.Fingerprint}|{info?.Plan}|{keyStep && model.KeyPage != null}|{busy}|{error}|{code}|{(sessions == null ? "" : string.Join(",", sessions.Select(x => x.Id)))}|{sessionsError}|{model.Running.Count(r => r.StartsWith("session/"))}|{(users == null ? "" : string.Join(",", users.Select(u => u.Username + (u.Disabled ? "-" : ""))))}|{usersError}|{model.Running.Count(r => r.StartsWith($"disable/{known.Id}/"))}";
        if (now == shown) return;
        var opened = info != null && !shown.StartsWith("True");
        shown = now;
        if (opened) _ = Load();
        Build();
    }

    async Task Load()
    {
        _ = team.Load();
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
        catch (PlaintextException.KeyNeeded) { keyStep = true; pw.Password = ""; }
        catch (Exception e) { error = Text.Error(e); }
        finally { busy = false; Refresh(); }
    }

    void Build()
    {
        if (changing != null) { host.Child = changing; return; }
        if (verify != null) { host.Child = verify.View; return; }
        var info = Info;
        var sk = model.Store.SecretKey(known.Id);
        var back = Icon(Symbol.Back, "Settings", Leave);
        back.HorizontalAlignment = HorizontalAlignment.Left;
        var col = Col(12, back, Title(known.Username, 26), Muted(known.Host, 14));

        var who = Col(8,
            Col(2, Label("Username"), T(known.Username, 14, mono: true)),
            Col(2, Label("Server"), T(known.Server, 14, mono: true).Also(t => t.IsTextSelectionEnabled = true)));
        if (info != null)
        {
            who.Children.Add(Col(2, Label("Your fingerprint"), T(info.Fingerprint, 14, mono: true).Also(t => t.IsTextSelectionEnabled = true)));
            if (info.Admin) who.Children.Add(Muted("Server admin"));
        }
        col.Children.Add(Card(who, 14));

        if (info?.Plan is { } plan)
        {
            var p = Col(6, Col(2, Label("Plan"), T(Text.Plan(plan))));
            if (plan.Lapsed) p.Children.Add(Muted("This account is read-only until its plan is renewed. You can still read and export items and delete them for good, and new changes wait on this PC until then. If it stays read-only for 12 months with no sign-in, it may be deleted, along with the vaults nobody else uses.", 12));
            // Rust passes on only a Stripe page on Stripe's own host. Windows has no app store between us and paying.
            if (plan.Checkout is { } url && Uri.TryCreate(url, UriKind.Absolute, out var page) && page.Scheme == "https")
                p.Children.Add(new HyperlinkButton { Content = $"Subscribe at {page.Host}", NavigateUri = page, Padding = new Thickness(0, 4, 0, 4) });
            // Rust passes on only Stripe's portal or a store's subscriptions page.
            if (plan.Manage is { } m && Uri.TryCreate(m, UriKind.Absolute, out var manage) && manage.Scheme == "https")
                p.Children.Add(new HyperlinkButton { Content = $"Manage subscription at {manage.Host}", NavigateUri = manage, Padding = new Thickness(0, 4, 0, 4) });
            col.Children.Add(Card(p, 14));
        }

        if (info == null)
        {
            col.Children.Add(Label("Locked").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (keyStep && model.KeyPage != null) col.Children.Add(new KeyStep(model, model.FinishUnlock).View);
            else
            {
                keyStep = false;
                pw.Header = Header($"Password for {known.Username}");
                AutomationProperties.SetName(pw, $"Password for {known.Username}");
                pw.IsEnabled = !busy;
                col.Children.Add(pw.Detach());
                if (ErrorNote(error) is { } e) col.Children.Add(e);
                col.Children.Add(Primary(busy ? "Unlocking…" : "Unlock", () => _ = Unlock(), !busy).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Left; b.MinWidth = 160; }));
            }
        }
        else
        {
            col.Children.Add(team.View.Detach());
            col.Children.Add(Label("Add a device").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            col.Children.Add(Muted("On the new device, choose Sign in, then Scan from another device. This code holds your Secret Key, so only show it to your own devices."));
            if (code != null)
            {
                col.Children.Add(QrImage(code, 240, "Sign-in code").Also(i => i.HorizontalAlignment = HorizontalAlignment.Left));
                col.Children.Add(Spread(Muted("It hides itself in a minute.", 12), Link("Hide it now", () => { code = null; Refresh(); })));
            }
            else col.Children.Add(Secondary("Show the code", ShowCode, sk != null).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));

            col.Children.Add(Label("Emergency Kit").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (sk == null) col.Children.Add(Note(Model.LostKey));
            else
            {
                col.Children.Add(Row(8,
                    Secondary("Save as PDF", () => _ = OnboardingScreen.SaveKitFile(model, sk, known.Server, known.Username), icon: Symbol.Save),
                    Secondary("Print", () => _ = OnboardingScreen.PrintKit(model, sk, known.Server, known.Username), icon: Symbol.Print),
                    Secondary("Copy as text", () => model.Copy(Kit.AsText(sk, known.Server, known.Username), "Emergency Kit"), icon: Symbol.Copy)));
            }

            col.Children.Add(Label("Password").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            col.Children.Add(Secondary("Change password", () => { changing = ChangePassword(); Build(); }, sk != null).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));

            col.Children.Add(Label("Devices").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            if (sessionsError != null) col.Children.Add(ErrorNote(sessionsError));
            else if (sessions == null) col.Children.Add(new ProgressRing { IsActive = true, Width = 24, Height = 24, HorizontalAlignment = HorizontalAlignment.Left });
            else
            {
                var list = Col(0);
                // The session Windows Hello keeps is this PC's too: signing it out would quietly turn Windows Hello off.
                var hello = model.Store.HelloSessionId(known.Id);
                foreach (var s in sessions)
                {
                    var ending = model.Running.Contains("session/" + s.Id);
                    var here = s.Current || s.Id == hello;
                    var row = Spread(Col(0, T(s.Device, 15), Muted(s.Current ? "This PC" : here ? "This PC, for Windows Hello" : $"Since {Text.Day(s.Created)}", 12)).Also(c => c.VerticalAlignment = VerticalAlignment.Center),
                        here ? null : new Button
                        {
                            Content = T("Sign out", 14, P.Danger),
                            IsEnabled = !ending,
                            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                            BorderThickness = new Thickness(0),
                        }.Also(b =>
                        {
                            AutomationProperties.SetName(b, $"Sign out {s.Device}");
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

            if (info.Admin) People(col, info);
        }

        var signOut = new Button
        {
            Content = T("Sign out of this account", 14, P.Danger),
            Margin = new Thickness(0, 16, 0, 24),
            MinHeight = 40,
            CornerRadius = new CornerRadius(8),
        };
        signOut.Click += async (_, _) =>
        {
            if (await Confirm(host.XamlRoot, $"Sign out of {known.Name}?", "This PC forgets the account and its Secret Key. To use it here again, sign in with its Emergency Kit.", "Sign out"))
                model.Act("signout/" + known.Id, () => model.SignOut(known.Id));
        };
        col.Children.Add(signOut);
        AutomationProperties.SetName(col, known.Name);
        host.Child = Ui.Page(col, 640);
    }

    /// <summary>Everyone else on the server, as Android's People: an admin disables anyone but themselves.</summary>
    void People(StackPanel col, AccountInfo info)
    {
        col.Children.Add(Label("Everyone on this server").Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
        if (usersError != null) { col.Children.Add(ErrorNote(usersError)); return; }
        if (users == null) { col.Children.Add(new ProgressRing { IsActive = true, Width = 24, Height = 24, HorizontalAlignment = HorizontalAlignment.Left }); return; }
        var others = users.Where(u => u.Username != info.Username).ToArray();
        if (others.Length == 0) { col.Children.Add(Muted("Nobody else has an account here yet.")); return; }
        var list = Col(0);
        foreach (var u in others)
        {
            var key = $"disable/{known.Id}/{u.Username}";
            var who = Col(0, T(u.Username, 15, u.Disabled ? P.Muted : null)).Also(c => c.VerticalAlignment = VerticalAlignment.Center);
            if (u.IsAgent) who.Children.Add(Muted(u.Owner is { } o ? $"Agent of {o}" : "Agent", 12));
            var row = Spread(who, u.Disabled
                ? Muted("Disabled", 14).Also(t => { t.VerticalAlignment = VerticalAlignment.Center; t.Margin = new Thickness(0, 0, 12, 0); })
                : new Button
                {
                    Content = T("Disable", 14, P.Danger),
                    IsEnabled = !model.Running.Contains(key),
                    Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
                    BorderThickness = new Thickness(0),
                }.Also(b =>
                {
                    AutomationProperties.SetName(b, $"Disable {u.Username}");
                    b.Click += async (_, _) =>
                    {
                        if (!await Confirm(host.XamlRoot, $"Disable {u.Username}?",
                            u.IsAgent ? "The agent can't sign in any more, and its sessions end. This can't be undone." : "They can't sign in any more, their devices are signed out, and their agents are disabled with them. This can't be undone.",
                            "Disable")) return;
                        model.Act(key, async () =>
                        {
                            try { await model.Call(c => c.DisableUser(known.Id, u.Username)); }
                            finally { await Load(); }
                        });
                    };
                }));
            row.MinHeight = 52;
            list.Children.Add(row);
        }
        col.Children.Add(Card(list, 12));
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
        if (keyStep && model.KeyPage != null) model.CancelKeyStep();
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

    async Task HideCode(int shown)
    {
        await Task.Delay(TimeSpan.FromMinutes(1));
        if (shown == codeShown) { code = null; Refresh(); }
    }

    /// <summary>A QR code on white (with its quiet zone), so it reads in the dark theme too.</summary>
    public static Image QrImage(string text, double size, string name)
    {
        using var gen = new QRCodeGenerator();
        using var data = gen.CreateQrCode(text, QRCodeGenerator.ECCLevel.M);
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
        var current = Password("Current password", "", v => { old = v; Update(); });
        go = Primary("Change password", () => _ = Change(), false);
        async Task Change()
        {
            if (working) return;
            working = true;
            errorText.Text = "";
            Update();
            try
            {
                await model.ChangePassword(known.Id, old, password);
                model.Flash("Password changed");
                // The login signup saved isn't edited along with it.
                model.Warn("If your Personal vault has a login for this Plaintext account, update its password there too.");
                working = false;
                Close();
                // The server ended the other sessions.
                _ = Load();
            }
            catch (Exception e) { errorText.Text = Text.Error(e); }
            finally { working = false; Update(); }
        }
        cancel = Secondary("Cancel", Close);
        back = Icon(Symbol.Back, "Back", Close);
        back.HorizontalAlignment = HorizontalAlignment.Left;
        return Ui.Page(Col(16,
            back,
            Title("Change password", 26),
            Muted(known.Name, 14),
            current,
            OnboardingScreen.NewPassword(model, () => host.XamlRoot, "New password", "", v => { password = v; Update(); }),
            Muted("Your other devices sign in again with the new password. Your Secret Key stays the same.", 12),
            errorText,
            Row(12, go.Also(b => b.MinWidth = 180), cancel.Also(b => b.MinWidth = 120))), 640);
    }
}
