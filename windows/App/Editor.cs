using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using Windows.System;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Add or edit an item: title, the login's username, password (eye, a fresh one, the generator), websites and one-time
/// code, each section's fields, Add field, notes and tags. Save is always visible; leaving with changes asks first.
/// </summary>
sealed class Editor
{
    static readonly (string Kind, string Name)[] FieldKinds =
    [
        ("text", "Text"), ("concealed", "Hidden"), ("url", "Website"), ("email", "Email"), ("phone", "Phone"),
        ("date", "Date"), ("month_year", "Month and year"), ("otp", "One-time code"), ("address", "Address"), ("ssh_key", "SSH key"),
    ];

    public readonly ItemRef? Ref;
    readonly Model model;
    readonly HomeScreen home;
    readonly string account, vault;
    readonly string? item;
    /// <summary>A new item's id, made up front: a save the server refused still leaves the item on this PC, and saving again must edit it.</summary>
    readonly string newId = Ffi.NewItemId();
    readonly ItemData original;
    ItemData d;
    bool busy;
    readonly Border host = new();
    readonly TextBlock error = new() { TextWrapping = TextWrapping.Wrap, FontSize = 13 };
    readonly Button save;

    /// <summary><paramref name="original"/>, when given, is what's stored: <paramref name="data"/> then starts as an unsaved change of it.</summary>
    public Editor(Model model, HomeScreen home, string account, string vault, string? item, ItemData data, ItemData? original = null)
    {
        this.model = model;
        this.home = home;
        this.account = account;
        this.vault = vault;
        this.item = item;
        Ref = item == null ? null : new ItemRef(account, vault, item);
        this.original = original ?? data;
        d = data;
        error.Foreground = P.Danger;
        save = Primary("Save", () => _ = Save());
        save.HorizontalAlignment = HorizontalAlignment.Right;
        save.MinWidth = 96;
        ToolTipService.SetToolTip(save, "Save (Ctrl+S)");
        Build();
    }

    public UIElement View => host;
    public bool Dirty => !Same(d, original);

    static bool Same(ItemData a, ItemData b) =>
        a.Title == b.Title && a.Username == b.Username && a.Password == b.Password && a.Totp == b.Totp && a.Notes == b.Notes && a.ConcealNotes == b.ConcealNotes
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
        // Not while saving: the save would land with its error nowhere to show.
        if (busy) return;
        if (Dirty) _ = AskDiscard(() => home.EditorClosed(null)); else home.EditorClosed(null);
    }

    public async Task AskDiscard(Action discard)
    {
        if (await Confirm(host.XamlRoot, "Discard your changes?", "", "Discard changes", no: "Keep editing")) discard();
    }

    async Task Save()
    {
        if (busy) return;
        if (d.Totp.Trim().Length > 0 && Ffi.TotpCode(d.Totp.Trim()) == null) { error.Text = "That isn't a valid one-time code setup."; return; }
        busy = true;
        save.IsEnabled = false;
        error.Text = "";
        try
        {
            await model.Save(account, vault, item, newId, d);
            // Locked meanwhile (a slow server can take a while): the lock closed the editor already.
            if (model.Locked) return;
            home.EditorClosed(new ItemRef(account, vault, item ?? newId));
            model.Flash("Saved");
        }
        catch (Exception e) { error.Text = Text.Error(e); }
        finally { busy = false; save.IsEnabled = true; }
    }

    void Build()
    {
        var loginish = d.Kind is "login" or "password";
        var col = Col(14);
        var title = item == null ? $"New {Text.KindName(d.Kind)}" : "Edit";
        col.Children.Add(Spread(Row(8, Icon(Symbol.Cancel, "Cancel", Cancel), T(title, 22, semibold: true).Also(t => t.VerticalAlignment = VerticalAlignment.Center)), save.Detach()));
        col.Children.Add(error.Detach());
        var titleBox = Field("Title", d.Title, v => d = d with { Title = v }, Text.KindName(d.Kind));
        titleBox.Loaded += (_, _) => titleBox.Focus(FocusState.Programmatic);
        col.Children.Add(titleBox);
        if (model.Vault(account, vault) is { } v) col.Children.Add(Muted($"In {v.Name}", 12));
        if (loginish)
        {
            if (d.Kind == "login") col.Children.Add(Field("Username", d.Username, x => d = d with { Username = x }));
            col.Children.Add(PasswordEditor("Password", d.Password, x => d = d with { Password = x }));
            if (d.Kind == "login")
            {
                for (var i = 0; i < d.Urls.Length; i++)
                {
                    var index = i;
                    var url = Field("Website", d.Urls[i], x => d = d with { Urls = [.. d.Urls.Select((u, j) => j == index ? x : u)] }, mono: false);
                    col.Children.Add(Spread(url, Icon(Symbol.Remove, "Remove website", () => { d = d with { Urls = [.. d.Urls.Where((_, j) => j != index)] }; Build(); }).Also(b => b.VerticalAlignment = VerticalAlignment.Bottom)));
                }
                col.Children.Add(Link("Add website", () => { d = d with { Urls = [.. d.Urls, ""] }; Build(); }).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left));
                col.Children.Add(Field("One-time code", d.Totp, x => d = d with { Totp = x }, "Paste an otpauth:// link or the setup key", mono: true));
            }
        }
        for (var si = 0; si < d.Sections.Length; si++) col.Children.Add(SectionEditor(si));
        var add = new DropDownButton { Content = "Add field" };
        var menu = new MenuFlyout();
        foreach (var (kind, name) in FieldKinds)
        {
            var mi = new MenuFlyoutItem { Text = name };
            mi.Click += (_, _) =>
            {
                var f = new FieldData(name, kind, "", "");
                var sections = d.Sections.ToList();
                if (sections.Count == 0) sections.Add(new SectionData("", [f]));
                else sections[^1] = sections[^1] with { Fields = [.. sections[^1].Fields, f] };
                d = d with { Sections = [.. sections] };
                Build();
            };
            menu.Items.Add(mi);
        }
        add.Flyout = menu;
        col.Children.Add(add);
        var notes = new TextBox { Header = "Notes", Text = d.Notes, AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, MinHeight = 96, CornerRadius = new CornerRadius(8) };
        notes.TextChanged += (_, _) => d = d with { Notes = notes.Text };
        col.Children.Add(notes);
        var hide = new ToggleSwitch { Header = "Hide notes until revealed", IsOn = d.ConcealNotes };
        hide.Toggled += (_, _) => d = d with { ConcealNotes = hide.IsOn };
        col.Children.Add(hide);
        col.Children.Add(Col(6, Field("Tags", string.Join(", ", d.Tags), x => d = d with { Tags = [.. x.Split(',').Select(t => t.TrimStart())] }), Muted("Separate tags with commas.", 12)));
        host.Child = Ui.Page(col, 760);
    }

    UIElement SectionEditor(int si)
    {
        var s = d.Sections[si];
        var col = Col(10);
        if (s.Title.Length > 0) col.Children.Add(Label(s.Title));
        for (var fi = 0; fi < s.Fields.Length; fi++)
        {
            var index = fi;
            var f = s.Fields[fi];
            void Set(string value)
            {
                var fields = d.Sections[si].Fields.ToArray();
                fields[index] = fields[index] with { Value = value };
                var sections = d.Sections.ToArray();
                sections[si] = sections[si] with { Fields = fields };
                d = d with { Sections = sections };
            }
            var remove = Icon(Symbol.Remove, "Remove field", () =>
            {
                var sections = d.Sections.ToArray();
                sections[si] = sections[si] with { Fields = [.. sections[si].Fields.Where((_, j) => j != index)] };
                d = d with { Sections = sections };
                Build();
            });
            remove.VerticalAlignment = VerticalAlignment.Bottom;
            UIElement editor;
            if (f.Kind == "concealed" && f.Label.Contains("password", StringComparison.OrdinalIgnoreCase)) editor = PasswordEditor(f.Label, f.Value, Set);
            else if (Text.Concealed(f.Kind) || f.Kind == "otp")
            {
                editor = f.Kind == "ssh_key"
                    ? new TextBox { Header = f.Label.Length == 0 ? "Hidden" : f.Label, Text = f.Value, AcceptsReturn = true, FontFamily = Mono, TextWrapping = TextWrapping.Wrap, CornerRadius = new CornerRadius(8) }.Also(t => t.TextChanged += (_, _) => Set(t.Text))
                    : Password(f.Label.Length == 0 ? "Hidden" : f.Label, f.Value, Set);
                editor = Spread(editor, remove);
            }
            else
            {
                var box = Field(f.Label.Length == 0 ? "Field" : f.Label, f.Value, Set, f.Kind switch { "date" => "YYYY-MM-DD", "month_year" => "MM/YYYY", _ => null }, mono: f.Kind == "card_number");
                if (f.Kind == "address") { box.AcceptsReturn = true; box.TextWrapping = TextWrapping.Wrap; }
                editor = Spread(box, remove);
            }
            col.Children.Add(editor);
        }
        return col;
    }

    /// <summary>The password field: the eye, a fresh password from the last generator settings, and the generator.</summary>
    UIElement PasswordEditor(string label, string value, Action<string> onChange)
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
            AutomationProperties.SetName(eye, on ? "Hide password" : "Show password");
            ToolTipService.SetToolTip(eye, on ? "Hide password" : "Show password");
        }
        eye = Icon(Symbol.View, "Show password", () => Reveal(ReferenceEquals(box.Content, hidden)));
        var refresh = Icon(Symbol.Refresh, "Replace with a new password", () => { Set(GenOptions.For(model.Store, GenScope.Item)); Reveal(true); }, P.Accent);
        var wand = Icon(Symbol.Edit, "Generate a password", async () =>
        {
            if (await GeneratorDialog.Show(host.XamlRoot, model, GenScope.Item) is string g) { Set(g); Reveal(true); }
        }, P.Accent);
        wand.Content = Glyph("\uE945", 16, P.Accent);
        foreach (var b in new[] { eye, refresh, wand }) b.VerticalAlignment = VerticalAlignment.Bottom;
        return Col(8, Spread(box, eye, refresh, wand), meter);
    }
}
