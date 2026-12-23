using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>Item templates people make themselves (DESIGN "Item templates"): the dialog that makes and changes one, and deleting one.</summary>
static class Templates
{
    static FieldData NewField => new("Label", "text", "", "");

    /// <summary>An empty one, with a field to start.</summary>
    public static TemplateData Blank => new(Ffi.NewItemId(), "", "", "", [new SectionData("", [NewField])]);

    static bool Same(TemplateData a, TemplateData b) =>
        a.Name == b.Name && a.Icon == b.Icon && a.Sections.Length == b.Sections.Length
        && a.Sections.Zip(b.Sections).All(p => p.First.Title == p.Second.Title && p.First.Fields.SequenceEqual(p.Second.Fields));

    public static async Task Delete(Model model, XamlRoot root, OwnTemplate o)
    {
        var stays = o.Vault.Members.Length > 1 ? Lf("Everyone in {vault} loses it. Items made from it stay as they are.", ("vault", Text.VaultName(o.Vault.Name))) : L("Items made from it stay as they are.");
        var e = model.Epoch;
        if (!await Confirm(root, Lf("Delete the template {name}?", ("name", o.Template.Name)), stays, L("Delete")) || model.Epoch != e) return;
        try { await model.KeepTemplate(o.Vault.AccountId, o.Vault.Id, o.Template.Id, null); }
        catch (Exception x) { if (model.Epoch == e) model.Show(x); }
    }

    /// <summary>New template, Edit template and Save as template: its name, vault, picture, and its fields with their types.</summary>
    public static async Task Edit(Model model, XamlRoot root, string account, string vault, TemplateData template, bool isNew)
    {
        var d = template;
        var e = model.Epoch;
        var (busy, done) = (false, false);
        var dialog = new ContentDialog
        {
            XamlRoot = root,
            Title = isNew ? L("New template") : L("Edit template"),
            PrimaryButtonText = L("Save"),
            CloseButtonText = L("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        }.Localized();
        void Ready() => dialog.IsPrimaryButtonEnabled = !busy && d.Name.Trim().Length > 0;
        var error = SharingPage.ErrorText();
        var name = Field(L("Name"), d.Name, v => { d = d with { Name = v }; Ready(); });
        name.MaxLength = 60;
        name.Loaded += (_, _) => name.Focus(FocusState.Programmatic);
        var col = Col(14, name);
        if (isNew)
        {
            var vaults = model.Vaults.Where(v => v.Role is Role.Writer or Role.Owner).ToArray();
            string Named(VaultInfo v) => model.Accounts.Length > 1 ? $"{Text.VaultName(v.Name)} ({model.Accounts.FirstOrDefault(a => a.Id == v.AccountId)?.Username})" : Text.VaultName(v.Name);
            var pick = new ComboBox { Header = L("Vault"), ItemsSource = vaults.Select(Named).ToList(), SelectedIndex = Array.FindIndex(vaults, v => v.AccountId == account && v.Id == vault), HorizontalAlignment = HorizontalAlignment.Stretch };
            pick.SelectionChanged += (_, _) => { if (pick.SelectedIndex >= 0) (account, vault) = (vaults[pick.SelectedIndex].AccountId, vaults[pick.SelectedIndex].Id); };
            col.Children.Add(pick);
        }
        var kindNote = d.Kind.Length > 0 ? Muted(Lf("Items made from it are of the kind {kind}.", ("kind", Text.KindName(d.Kind))), 12) : null;
        col.Children.Add(Col(4, kindNote, Muted(isNew ? L("Everyone in this vault can use it.") : L("Items already made from it don’t change."), 12)));

        var icons = Wrap(6);
        var tiles = new List<ToggleButton>();
        foreach (var (id, words) in Ffi.TemplateIcons().Select(i => (i.Id, Lookup(i.Name))).Prepend(("", L("The kind’s own icon"))))
        {
            var b = new ToggleButton { Content = Glyph(HomeScreen.KindGlyph(d.Kind, id), 18), IsChecked = d.Icon == id, Width = 44, Height = 40, Padding = new Thickness(0) };
            AutomationProperties.SetName(b, words);
            ToolTipService.SetToolTip(b, words);
            // Always one on.
            b.Click += (_, _) => { d = d with { Icon = id }; foreach (var x in tiles) Tint(x, x == b); };
            Tint(b, d.Icon == id);
            tiles.Add(b);
            icons.Children.Add(b);
        }
        col.Children.Add(Col(6, Label(L("Icon")), icons));

        var sections = Col(14);
        col.Children.Add(sections);
        void Build()
        {
            sections.Children.Clear();
            for (var si = 0; si < d.Sections.Length; si++) sections.Children.Add(Card(Section(si), 12));
        }
        void Set(int si, SectionData? s) { d = d with { Sections = [.. d.Sections.Select((x, i) => i == si ? s : x).OfType<SectionData>()] }; }
        UIElement Section(int si)
        {
            var c = Col(8, Field(L("Section name"), d.Sections[si].Title, v => Set(si, d.Sections[si] with { Title = v })).Also(b => b.MaxLength = 100));
            for (var fi = 0; fi < d.Sections[si].Fields.Length; fi++)
            {
                var index = fi;
                var f = d.Sections[si].Fields[fi];
                void SetField(FieldData? to)
                {
                    var fields = d.Sections[si].Fields.Select((x, i) => i == index ? to : x).OfType<FieldData>().ToArray();
                    Set(si, fields.Length == 0 ? null : d.Sections[si] with { Fields = fields });
                }
                var label = Field("", f.Label, v => SetField(d.Sections[si].Fields[index] with { Label = v }), L("Label"));
                label.Header = null;
                label.MaxLength = 100;
                label.VerticalAlignment = VerticalAlignment.Center;
                AutomationProperties.SetName(label, L("Label"));
                // One this app doesn't offer keeps its place, by its id.
                var kinds = Editor.FieldKinds.Select(k => (k.Kind, Name: Lookup(k.Name))).ToList();
                if (!kinds.Any(k => k.Kind == f.Kind)) kinds.Add((f.Kind, f.Kind.Replace('_', ' ')));
                var type = new ComboBox { ItemsSource = kinds.Select(k => k.Name).ToList(), SelectedIndex = kinds.FindIndex(k => k.Kind == f.Kind), Width = 150, VerticalAlignment = VerticalAlignment.Center };
                AutomationProperties.SetName(type, L("Type"));
                type.SelectionChanged += (_, _) => { if (type.SelectedIndex >= 0) SetField(d.Sections[si].Fields[index] with { Kind = kinds[type.SelectedIndex].Kind }); };
                c.Children.Add(Spread(label, type, Icon(Symbol.Remove, L("Remove field"), () => { SetField(null); Build(); })));
            }
            c.Children.Add(Link(L("Add field"), () => { Set(si, d.Sections[si] with { Fields = [.. d.Sections[si].Fields, NewField] }); Build(); }).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left));
            return c;
        }
        Build();
        col.Children.Add(Secondary(L("Add section"), () => { d = d with { Sections = [.. d.Sections, new SectionData("", [NewField])] }; Build(); }, icon: Symbol.Add).Also(b => b.HorizontalAlignment = HorizontalAlignment.Left));
        if (d.Kind is "login" or "password") col.Children.Add(Muted(L("The username, password, websites and one-time code are always there."), 12));
        dialog.Content = Col(8, error, new ScrollViewer { Content = col, MinWidth = 460, MaxHeight = 520, Padding = new Thickness(0, 0, 14, 0) });
        Ready();
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            args.Cancel = true;
            busy = true;
            error.Text = "";
            Ready();
            try { await model.KeepTemplate(account, vault, d.Id, d); done = true; }
            catch (Exception x) { error.Text = Text.Error(x); }
            busy = false;
            Ready();
            if (!done) name.Focus(FocusState.Programmatic); // Save lost it while it was off
            if (done && model.Epoch == e) { dialog.Hide(); model.Flash(L("Saved")); }
        };
        // Only one dialog can be open, so leaving with changes closes this one, asks, and may open it again.
        do await dialog.ShowAsync();
        while (!done && model.Epoch == e && !Same(d, template) && !await Confirm(root, L("Discard your changes?"), "", L("Discard changes"), no: L("Keep editing")) && model.Epoch == e);
    }

    static void Tint(ToggleButton b, bool on)
    {
        b.IsChecked = on;
        ((FontIcon)b.Content).Foreground = on ? P.AccentFg : P.Accent;
    }
}
