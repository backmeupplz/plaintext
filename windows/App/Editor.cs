using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using uniffi.plaintext_ffi;
using Windows.System;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Add or edit an item: title, the login's username, password (eye, a fresh one, the generator), websites and one-time
/// code (pasted or scanned), each section's fields, Add field and Add section, notes and tags. Save is always visible;
/// leaving with changes asks first.
/// </summary>
sealed class Editor
{
    public static readonly (string Kind, string Name)[] FieldKinds =
    [
        ("text", /* i18n */ "Text"), ("concealed", /* i18n */ "Hidden"), ("url", /* i18n */ "Website"), ("email", /* i18n */ "Email"),
        ("phone", /* i18n */ "Phone"), ("date", /* i18n */ "Date"), ("month_year", /* i18n */ "Month and year"),
        ("otp", /* i18n */ "One-time code"), ("sign_in", /* i18n */ "Sign in with"), ("address", /* i18n */ "Address"),
        ("location", /* i18n */ "Location"), ("ssh_key", /* i18n */ "SSH key"),
    ];

    public readonly ItemRef? Ref;
    readonly Model model;
    readonly HomeScreen home;
    readonly string account, vault;
    readonly string? item;
    /// <summary>A new item's id, made up front (kept when a refused Save opens the editor again).</summary>
    readonly string newId = Ffi.NewItemId();
    readonly ItemData original;
    ItemData d;
    readonly Border host = new();
    readonly TextBlock error = new() { TextWrapping = TextWrapping.Wrap, FontSize = 13 };
    readonly Button save;
    /// <summary>SSH keys being made: Save waits for them.</summary>
    int making;

    /// <summary><paramref name="original"/>, when given, is what's stored: <paramref name="data"/> then starts as an unsaved change of it.</summary>
    public Editor(Model model, HomeScreen home, string account, string vault, string? item, ItemData data, ItemData? original = null)
    {
        this.model = model;
        this.home = home;
        this.account = account;
        this.vault = vault;
        this.item = item;
        Ref = item == null ? null : new ItemRef(account, vault, item);
        this.original = Parted(original ?? data);
        d = Parted(data);
        error.Foreground = P.Danger;
        save = Primary(L("Save"), () => _ = Save());
        save.HorizontalAlignment = HorizontalAlignment.Right;
        save.MinWidth = 96;
        ToolTipService.SetToolTip(save, Lf("Save ({keys})", ("keys", "Ctrl+S")));
        Build();
    }

    /// <summary>A card's address in its separate fields, one from before they were, or just added.</summary>
    static ItemData Parted(ItemData d) => d with { Sections = Ffi.SplitAddress(d.Kind, d.Sections) };

    public UIElement View => host;
    public bool Dirty => !Same(d, original);

    static bool Same(ItemData a, ItemData b) =>
        a.Title == b.Title && a.Username == b.Username && a.Password == b.Password && a.Totp == b.Totp && a.Notes == b.Notes && a.ConcealNotes == b.ConcealNotes
        && a.ExactHost == b.ExactHost
        && a.Urls.SequenceEqual(b.Urls) && a.Tags.SequenceEqual(b.Tags)
        && a.Sections.Length == b.Sections.Length && a.Sections.Zip(b.Sections).All(p => p.First.Title == p.Second.Title && p.First.Fields.SequenceEqual(p.Second.Fields));

    public bool Shortcut(VirtualKey key, VirtualKeyModifiers mods)
    {
        if (key == VirtualKey.S && mods.HasFlag(VirtualKeyModifiers.Control)) { _ = Save(); return true; }
        if (key == VirtualKey.Escape) { Cancel(); return true; }
        return false;
    }

    void Cancel()
    {
        if (Dirty) _ = AskDiscard(() => home.EditorClosed(null)); else home.EditorClosed(null);
    }

    public async Task AskDiscard(Action discard)
    {
        if (await Confirm(host.XamlRoot, L("Discard your changes?"), "", L("Discard changes"), no: L("Keep editing"))) discard();
    }

    async Task Save()
    {
        if (!save.IsEnabled) return;
        if (d.Totp.Trim().Length > 0 && Ffi.TotpCode(d.Totp.Trim()) == null) { error.Text = L("That isn't a valid one-time code setup."); return; }
        var (data, e) = (d, model.Epoch);
        // Saved on this PC first (Model.Save: milliseconds, no request), so the editor closes at once and the list shows
        // the change; the server gets it in the background (DESIGN "Saving an item").
        home.EditorClosed(null);
        try { await model.Save(account, vault, item, newId, data); }
        catch (Exception x)
        {
            // Not kept here (a vault this PC knows is read-only, say): the editor again, with what was typed.
            if (model.Epoch == e) home.EditAgain(this, Text.Error(x));
            return;
        }
        // Locked meanwhile: the lock closed everything already.
        if (model.Epoch != e) return;
        home.Saved(new ItemRef(account, vault, item ?? newId));
        model.Flash(L("Saved"));
    }

    /// <summary>Shown again after a Save this PC refused, saying why. Or opened with a one-time code over the one it had.</summary>
    public void Refused(string why) => error.Text = why;

    void Build()
    {
        var loginish = d.Kind is "login" or "password";
        var col = Col(14);
        var title = item == null ? Lf("New {kind}", ("kind", Text.KindName(d.Kind))) : L("Edit");
        col.Children.Add(Spread(Row(8, Icon(Symbol.Cancel, L("Cancel"), Cancel), T(title, 22, semibold: true).Also(t => t.VerticalAlignment = VerticalAlignment.Center)), save.Detach()));
        col.Children.Add(error.Detach());
        var titleBox = Field(L("Title"), d.Title, v => d = d with { Title = v }, Text.KindName(d.Kind));
        titleBox.Loaded += (_, _) => titleBox.Focus(FocusState.Programmatic);
        col.Children.Add(titleBox);
        if (model.Vault(account, vault) is { } v) col.Children.Add(Muted(Lf("In {vault}", ("vault", Text.VaultName(v.Name))), 12));
        if (loginish)
        {
            if (d.Kind == "login")
            {
                var name = Field(L("Username"), d.Username, x => d = d with { Username = x });
                var wand = Wand(L("Generate a username"), async () => { if (await GeneratorDialog.Username(host.XamlRoot, model, Site) is string g) name.Text = g; });
                col.Children.Add(Spread(name, wand));
            }
            col.Children.Add(PasswordEditor(L("Password"), d.Password, x => d = d with { Password = x }));
            if (d.Kind == "login")
            {
                for (var i = 0; i < d.Urls.Length; i++)
                {
                    var index = i;
                    var url = Field(L("Website"), d.Urls[i], x => d = d with { Urls = [.. d.Urls.Select((u, j) => j == index ? x : u)] }, mono: false);
                    col.Children.Add(Spread(url, Icon(Symbol.Remove, L("Remove website"), () => { d = d with { Urls = [.. d.Urls.Where((_, j) => j != index)] }; Build(); }).Also(b => b.VerticalAlignment = VerticalAlignment.Bottom)));
                }
                col.Children.Add(Link(L("Add website"), () => { d = d with { Urls = [.. d.Urls, ""] }; Build(); }).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left));
                var exact = new CheckBox { Content = L("Fill only on this subdomain"), IsChecked = d.ExactHost };
                exact.Click += (_, _) => d = d with { ExactHost = exact.IsChecked == true };
                col.Children.Add(Col(0, exact, Muted(L("A login for app.example.com fills there and on anything under it, like www.app.example.com, but not on example.com."), 12)));
                var scan = Secondary(L("Scan QR code"), () => _ = ScanOtp(), icon: Symbol.Camera);
                scan.VerticalAlignment = VerticalAlignment.Bottom;
                col.Children.Add(Spread(Field(L("One-time code"), d.Totp, x => d = d with { Totp = x }, L("Paste an otpauth:// link or the setup key"), mono: true), scan));
            }
        }
        boxes.Clear();
        for (var si = 0; si < d.Sections.Length; si++) col.Children.Add(SectionEditor(si));
        var add = new DropDownButton { Content = L("Add field") };
        var menu = new MenuFlyout();
        foreach (var (kind, name) in FieldKinds)
        {
            var mi = new MenuFlyoutItem { Text = Lookup(name) };
            mi.Click += async (_, _) =>
            {
                if (await FieldName(name, L("Add")) is not { } label) return;
                var f = new FieldData(label, kind, "", "");
                var sections = d.Sections.ToList();
                if (sections.Count == 0) sections.Add(new SectionData("", [f]));
                else sections[^1] = sections[^1] with { Fields = [.. sections[^1].Fields, f] };
                d = Parted(d with { Sections = [.. sections] });
                Build();
            };
            menu.Items.Add(mi);
        }
        add.Flyout = menu;
        col.Children.Add(Row(8, add, Secondary(L("Add section"), () => _ = AddSection(), icon: Symbol.Add)));
        // AcceptsReturn before Text, here and below: without it a TextBox keeps only the first line it's given.
        var notes = new TextBox { Header = L("Notes"), AcceptsReturn = true, Text = d.Notes, TextWrapping = TextWrapping.Wrap, MinHeight = 96, CornerRadius = new CornerRadius(8) };
        notes.TextChanged += (_, _) => d = d with { Notes = notes.Text.ReplaceLineEndings("\n") }; // it gives \r
        col.Children.Add(notes);
        var hide = new ToggleSwitch { Header = L("Hide notes until revealed"), IsOn = d.ConcealNotes, OnContent = L("On"), OffContent = L("Off") };
        hide.Toggled += (_, _) => d = d with { ConcealNotes = hide.IsOn };
        col.Children.Add(hide);
        col.Children.Add(Col(6, TagField(model, Field(L("Tags"), string.Join(", ", d.Tags), x => d = d with { Tags = [.. x.Split(',').Select(t => t.TrimStart())] })), Muted(L("Separate tags with commas."), 12)));
        host.Child = Ui.Page(col, 760);
    }

    /// <summary>
    /// <paramref name="box"/>, a field of tags separated by commas, which offers the ones in use as chips under it while it
    /// has the keyboard (UI.md "The editor"). Picking one leaves the keyboard in the field, ready for the next.
    /// </summary>
    public static StackPanel TagField(Model model, TextBox box)
    {
        // One Tab stop after the field, with the arrows between the chips.
        var chips = Wrap(6);
        chips.TabFocusNavigation = KeyboardNavigationMode.Once;
        chips.XYFocusKeyboardNavigation = XYFocusKeyboardNavigationMode.Enabled;
        var col = Col(0, box, chips);
        string[] shown = [];
        void Offer(string[] tags)
        {
            if (tags.SequenceEqual(shown)) return;
            shown = tags;
            chips.Children.Clear();
            chips.Margin = new Thickness(0, tags.Length > 0 ? 8 : 0, 0, 0);
            foreach (var tag in tags)
            {
                var chip = new Button
                {
                    Content = T("#" + tag, 13, wrap: false),
                    MaxWidth = 240,
                    MinHeight = 32,
                    Padding = new Thickness(10, 4, 10, 4),
                    CornerRadius = new CornerRadius(6),
                    AllowFocusOnInteraction = false, // a click leaves the keyboard where it is
                };
                AutomationProperties.SetName(chip, tag);
                chip.Click += (_, _) =>
                {
                    box.Focus(FocusState.Programmatic); // from a chip pressed with the keyboard, before it goes
                    box.Text = Ffi.PickTag(box.Text, tag);
                    box.SelectionStart = box.Text.Length;
                };
                chips.Children.Add(chip);
            }
        }
        bool Here() => col.XamlRoot is { } root && FocusManager.GetFocusedElement(root) is UIElement e && (e == box || chips.Children.Contains(e));
        void Suggest() { if (Here()) Offer(model.Core.SuggestTags(box.Text)); }
        col.GotFocus += (_, _) => Suggest();
        box.TextChanged += (_, _) => Suggest();
        // The field is often the last thing in sight, with them under the edge.
        chips.SizeChanged += (_, _) => { if (shown.Length > 0) chips.StartBringIntoView(); };
        // Gone a moment after the keyboard is: at once, what's below would move from under the press that took it, and the click be lost.
        var leave = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(300) };
        leave.Tick += (_, _) => { leave.Stop(); if (!Here()) Offer([]); };
        col.LostFocus += (_, _) => leave.Start();
        return col;
    }

    /// <summary>A field's name, starting with <paramref name="label"/>'s, or null when cancelled.</summary>
    async Task<string?> FieldName(string label, string go) =>
        await Dialogs.AskName(host.XamlRoot, L("Field name"), go, Text.FieldNameTyped(label)) is { } name && !model.Locked ? Text.FieldNameKept(label, name) : null;

    /// <summary>A new section with a name, under the others, where Add field then puts new fields.</summary>
    async Task AddSection()
    {
        if (await Dialogs.AskName(host.XamlRoot, L("Add section"), L("Add")) is not { } name || model.Locked) return;
        // With a field to fill, as Add field makes one, so it's never an empty heading.
        var (kind, label) = FieldKinds[0];
        d = d with { Sections = [.. d.Sections, new SectionData(name, [new FieldData(label, kind, "", "")])] };
        Build();
    }

    async Task RenameSection(int si)
    {
        var was = d.Sections[si].Title;
        // An unnamed one starts empty, not with what a field without a name goes by.
        if (await Dialogs.AskName(host.XamlRoot, L("Section name"), L("Save"), was.Length == 0 ? "" : Text.FieldNameTyped(was)) is not { } name || model.Locked) return;
        d = d with { Sections = [.. d.Sections.Select((s, i) => i == si ? s with { Title = was.Length == 0 ? name : Text.FieldNameKept(was, name) } : s)] };
        Build();
    }

    /// <summary>Takes a section off with its fields, asking first when one of them holds something.</summary>
    async Task RemoveSection(int si)
    {
        if (d.Sections[si].Fields.Any(f => f.Value.Length > 0)
            && (!await Confirm(host.XamlRoot, L("Remove this section?"), L("This also removes the fields in it."), L("Remove section")) || model.Locked)) return;
        d = d with { Sections = [.. d.Sections.Where((_, i) => i != si)] };
        Build();
    }

    /// <summary>
    /// The one-time code's Scan QR code: from the webcam, the screen or an image, as signing in reads codes. A code that
    /// is a one-time code setup goes into the field; the field itself takes a pasted one.
    /// </summary>
    async Task ScanOtp()
    {
        ContentDialog dialog = null!;
        var epoch = model.Epoch;
        var input = new QrInput(model, L("That isn't a valid one-time code setup."), code =>
        {
            // Locked meanwhile: the lock closed the editor.
            if (model.Locked || model.Epoch != epoch) return Task.FromResult(false);
            d = d with { Totp = code.Trim() };
            dialog.Hide();
            Build();
            return Task.FromResult(true);
        }, c => Ffi.TotpCode(c) != null, placeholder: null);
        dialog = new ContentDialog { XamlRoot = host.XamlRoot, Title = L("Scan QR code"), Content = input.View, CloseButtonText = L("Cancel") }.Localized();
        await dialog.ShowAsync();
    }

    /// <summary>The one-line fields' boxes, by section and place: a card's number fills its Type's.</summary>
    readonly Dictionary<(int Section, int Field), TextBox> boxes = [];

    UIElement SectionEditor(int si)
    {
        var s = d.Sections[si];
        var col = Col(10);
        if (s.Title.Length > 0 || s.Fields.Length > 0)
        {
            var name = Label(s.Title.Length > 0 ? Lookup(s.Title) : d.Kind is "login" or "password" ? L("More fields") : L("Details"));
            name.VerticalAlignment = VerticalAlignment.Center;
            Button Option(Symbol symbol, string what, Func<int, Task> run) => Icon(symbol, what, () => _ = run(si)).Also(b => AutomationProperties.SetName(b, $"{what}: {name.Text}"));
            col.Children.Add(Spread(name, Option(Symbol.Rename, L("Rename"), RenameSection), Option(Symbol.Remove, L("Remove section"), RemoveSection)));
        }
        for (var fi = 0; fi < s.Fields.Length; fi++)
        {
            var index = fi;
            var f = s.Fields[fi];
            void Change(Func<FieldData, FieldData> to)
            {
                var fields = d.Sections[si].Fields.ToArray();
                var was = fields[index];
                fields[index] = to(was);
                // A box says it changed as it opens, too: only a card's changed number may say what its Type is.
                var number = f.Kind == "card_number" && fields[index].Value != was.Value;
                var sections = d.Sections.ToArray();
                sections[si] = sections[si] with { Fields = fields };
                d = d with { Sections = number ? Ffi.FillCardType(d.Kind, sections) : sections };
                if (!number) return;
                foreach (var ((at, i), box) in boxes)
                    if (sections[at].Fields[i].Value != d.Sections[at].Fields[i].Value) box.Text = d.Sections[at].Fields[i].Value;
            }
            void Set(string value) => Change(x => x with { Value = value });
            var rename = Icon(Symbol.Rename, L("Rename"), async () =>
            {
                if (await FieldName(f.Label, L("Save")) is not { } name) return;
                Change(x => x with { Label = name });
                Build();
            });
            rename.VerticalAlignment = VerticalAlignment.Bottom;
            var remove = Icon(Symbol.Remove, L("Remove field"), () =>
            {
                var sections = d.Sections.ToArray();
                sections[si] = sections[si] with { Fields = [.. sections[si].Fields.Where((_, j) => j != index)] };
                d = d with { Sections = sections };
                Build();
            });
            remove.VerticalAlignment = VerticalAlignment.Bottom;
            UIElement editor;
            if (f.Kind == "concealed" && f.Label.Contains("password", StringComparison.OrdinalIgnoreCase)) editor = PasswordEditor(Lookup(f.Label), f.Value, Set, rename, remove);
            else if (f.Kind is "concealed" or "ssh_key" or "otp")
            {
                editor = f.Kind == "ssh_key"
                    ? new TextBox { Header = Text.FieldName(f.Label, "Hidden"), AcceptsReturn = true, Text = f.Value, MaxHeight = 220, FontFamily = Mono, TextWrapping = TextWrapping.Wrap, CornerRadius = new CornerRadius(8) }.Also(t => t.TextChanged += (_, _) => Set(t.Text.ReplaceLineEndings("\n")))
                    : Password(Text.FieldName(f.Label, "Hidden"), f.Value, Set);
                editor = Spread(editor, rename, remove);
                if (f.Kind == "ssh_key") editor = Col(8, editor, SshKeys.Tools(model, n => save.IsEnabled = (making += n) == 0, () => d.Sections.ElementAtOrDefault(si)?.Fields.ElementAtOrDefault(index)?.Value ?? "", (was, key) => { d = Ffi.SshFill(d, (uint)si, (uint)index, was, key); Build(); }));
            }
            else
            {
                var (sample, shown) = (Text.DateSample, Text.FieldValue(f));
                // The box also says it changed when it's first filled in, which isn't an edit.
                var box = Field(Text.FieldName(f.Label), shown, v => { if (v != shown) { shown = v; Set(Ffi.DateTyped(f.Kind, v.ReplaceLineEndings("\n"), sample)); } }, f.Kind == "location" ? L("Address or coordinates") : Ffi.DateHint(f.Kind, sample), mono: f.Kind == "card_number");
                // Without it, a value of several lines (an import's) would be cut to its first.
                if (f.Kind == "address" || f.Value.Contains('\n')) { box.AcceptsReturn = true; box.Text = f.Value; box.TextWrapping = TextWrapping.Wrap; }
                boxes[(si, index)] = box;
                editor = f.Kind == "sign_in" ? Spread(box, Providers(box), rename, remove) : Spread(box, rename, remove);
                if (f.Kind == "location") editor = Col(6, editor, Location.Tools(model, box));
            }
            col.Children.Add(editor);
        }
        return col;
    }

    /// <summary>The well-known providers a login signs in with, to put in <paramref name="box"/>, which takes any other name typed.</summary>
    static Button Providers(TextBox box)
    {
        var menu = new MenuFlyout();
        foreach (var name in Ffi.SignInProviders()) menu.Items.Add(new MenuFlyoutItem { Text = name }.Also(i => i.Click += (_, _) => box.Text = name));
        Button button = null!;
        button = Icon(Symbol.More, L("Choose a provider"), () => menu.ShowAt(button));
        button.Content = Glyph("\uE70D", 14);
        button.VerticalAlignment = VerticalAlignment.Bottom;
        return button;
    }

    /// <summary>The item's website, for the generator's history.</summary>
    string Site => d.Urls.FirstOrDefault(u => u.Trim().Length > 0) ?? "";

    /// <summary>The button that opens the generator, beside its field.</summary>
    static Button Wand(string name, Action onClick) =>
        Icon(Symbol.Edit, name, onClick, P.Accent).Also(b => { b.Content = Glyph("\uE945", 16, P.Accent); b.VerticalAlignment = VerticalAlignment.Bottom; });

    /// <summary>The password field: the eye, a fresh password from the last generator settings, and the generator; then <paramref name="more"/>.</summary>
    UIElement PasswordEditor(string label, string value, Action<string> onChange, params UIElement[] more)
    {
        var current = value;
        var shown = new TextBox { Header = Header(label), Text = value, FontFamily = Mono, CornerRadius = new CornerRadius(8) };
        var hidden = new PasswordBox { Header = Header(label), Password = value, FontFamily = Mono, CornerRadius = new CornerRadius(8) };
        AutomationProperties.SetName(shown, label);
        AutomationProperties.SetName(hidden, label);
        var box = new ContentControl { Content = hidden, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        var meter = new ContentControl { HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = Strength(value) };
        void Set(string v, bool fromField = false)
        {
            if (v == current) return;
            current = v;
            if (!fromField || ReferenceEquals(box.Content, hidden)) shown.Text = v;
            if (!fromField || ReferenceEquals(box.Content, shown)) hidden.Password = v;
            meter.Content = Strength(v);
            onChange(v);
        }
        shown.TextChanged += (_, _) => Set(shown.Text, true);
        hidden.PasswordChanged += (_, _) => Set(hidden.Password, true);
        Button eye = null!;
        void Reveal(bool on)
        {
            box.Content = on ? shown : hidden;
            AutomationProperties.SetName(eye, on ? L("Hide password") : L("Show password"));
            ToolTipService.SetToolTip(eye, on ? L("Hide password") : L("Show password"));
        }
        eye = Icon(Symbol.View, L("Show password"), () => Reveal(ReferenceEquals(box.Content, hidden)));
        var refresh = Icon(Symbol.Refresh, L("Replace with a new password"), () =>
        {
            Set(GenOptions.For(model.Store, GenScope.Item));
            model.Core.RecordGenerated(current, false, Site);
            Reveal(true);
        }, P.Accent);
        var wand = Wand(L("Generate a password"), async () =>
        {
            if (await GeneratorDialog.Show(host.XamlRoot, model, GenScope.Item, Site) is string g) { Set(g); Reveal(true); }
        });
        foreach (var b in new[] { eye, refresh }) b.VerticalAlignment = VerticalAlignment.Bottom;
        return Col(8, Spread(box, [eye, refresh, wand, .. more]), meter);
    }
}
