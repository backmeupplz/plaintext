using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using Windows.Storage.Pickers;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>Windows' Open and Save dialogs. While one is up, "lock immediately" doesn't fire for it.</summary>
static class Files
{
    public static async Task<string?> Open(Model model)
    {
        var p = new FileOpenPicker { SuggestedStartLocation = PickerLocationId.DocumentsLibrary };
        p.FileTypeFilter.Add("*");
        WinRT.Interop.InitializeWithWindow.Initialize(p, MainWindow.Instance.Hwnd);
        model.External = true;
        try { return (await p.PickSingleFileAsync())?.Path; }
        finally { Returned(model); }
    }

    /// <summary>Where to save <paramref name="name"/>; its extension (or "All files") is the only choice offered.</summary>
    public static async Task<string?> Save(Model model, string name, string? type = null)
    {
        // Only a plain extension is offered as the type (Windows' dialog refuses others); the name keeps it either way.
        var ext = System.Text.RegularExpressions.Regex.IsMatch(Path.GetExtension(name), @"^\.[A-Za-z0-9]{1,16}$") ? Path.GetExtension(name) : "";
        var p = new FileSavePicker { SuggestedFileName = ext.Length > 0 ? Path.GetFileNameWithoutExtension(name) : name, SuggestedStartLocation = PickerLocationId.DocumentsLibrary };
        p.FileTypeChoices.Add(type ?? (ext.Length > 0 ? $"{ext.TrimStart('.').ToUpperInvariant()} file" : "File"), [ext.Length > 0 ? ext : "."]);
        WinRT.Interop.InitializeWithWindow.Initialize(p, MainWindow.Instance.Hwnd);
        model.External = true;
        try { return (await p.PickSaveFileAsync())?.Path; }
        finally { Returned(model); }
    }

    /// <summary>
    /// A file or Print dialog that was up (<see cref="Model.External"/>) is closed: if Plaintext isn't in front once
    /// it has had the chance to come back, the person left meanwhile, and "lock immediately" locks now.
    /// </summary>
    public static async void Returned(Model model)
    {
        model.External = false;
        await Task.Delay(500);
        if (!model.External && !Native.OursInFront()) model.Backgrounded();
    }

    /// <summary>
    /// What Plaintext opens itself: documents, pictures and media, never a program, script or shortcut, since someone
    /// who shares the vault could have put it there. An allow-list, as a script type an interpreter registers may not
    /// be on Windows' list of dangerous ones. A file without an extension only gets Windows' "open with" question.
    /// </summary>
    static readonly HashSet<string> Documents = new(StringComparer.OrdinalIgnoreCase)
    {
        ".pdf", ".txt", ".md", ".log", ".csv", ".json", ".rtf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".odt", ".ods", ".odp", ".epub",
        ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".webp", ".heic", ".heif", ".tif", ".tiff",
        ".mp3", ".m4a", ".wav", ".flac", ".ogg", ".mp4", ".m4v", ".mov", ".mkv", ".webm", ".avi",
    };

    public static bool Openable(string name) => Path.GetExtension(Text.FileName(name)) is var ext && (ext.Length == 0 || Documents.Contains(ext));

    public const string NotOpened = "Plaintext opens only documents, pictures and media itself. Save this file instead, and open it from there only if you trust it.";

    /// <summary>Open a decrypted attachment in its app.</summary>
    public static async void Launch(Model model, string path)
    {
        try
        {
            var file = await Windows.Storage.StorageFile.GetFileFromPathAsync(path);
            if (await Windows.System.Launcher.LaunchFileAsync(file)) return;
        }
        catch (Exception) { }
        model.Say($"Windows didn't open {Path.GetFileName(path)}. Save it instead, then open it from there.");
    }
}

/// <summary>The dialogs for vaults, moving items, import and export.</summary>
static class Dialogs
{
    static ContentDialog Make(XamlRoot root, string title, UIElement content, string primary) => new()
    {
        XamlRoot = root,
        Title = title,
        Content = content,
        PrimaryButtonText = primary,
        CloseButtonText = "Cancel",
        DefaultButton = ContentDialogButton.Primary,
    };

    static TextBox NameBox(ContentDialog d, string value)
    {
        var t = new TextBox { Header = "Name", Text = value, CornerRadius = new CornerRadius(8), MinWidth = 320 };
        d.IsPrimaryButtonEnabled = value.Trim().Length > 0;
        t.TextChanged += (_, _) => d.IsPrimaryButtonEnabled = t.Text.Trim().Length > 0;
        t.Loaded += (_, _) => { t.Focus(FocusState.Programmatic); t.SelectAll(); };
        return t;
    }

    static ComboBox Choice(string header, IEnumerable<string> names, int selected)
    {
        var c = new ComboBox { Header = header, ItemsSource = names.ToList(), HorizontalAlignment = HorizontalAlignment.Stretch };
        c.SelectedIndex = Math.Max(0, selected);
        return c;
    }

    static string AccountName(AccountInfo a) => Text.AccountLabel(a.Server, a.Username);

    /// <summary>New vault: its name, and its account when there are several.</summary>
    public static async Task NewVault(Model model, XamlRoot root)
    {
        var accounts = model.Accounts;
        if (accounts.Length == 0) return;
        var content = Col(12);
        var d = Make(root, "New vault", content, "Create");
        var name = NameBox(d, "");
        content.Children.Add(name);
        var account = accounts.Length > 1 ? Choice("Account", accounts.Select(AccountName), Array.FindIndex(accounts, a => a.Id == (model.Filter as Filter.Vault)?.Account)) : null;
        if (account != null) content.Children.Add(account);
        if (await d.ShowAsync() != ContentDialogResult.Primary || name.Text.Trim().Length == 0) return;
        model.CreateVault(accounts[account?.SelectedIndex ?? 0].Id, name.Text);
    }

    public static async Task Rename(Model model, XamlRoot root, VaultInfo v)
    {
        var content = Col(12);
        var d = Make(root, "Rename vault", content, "Save");
        var name = NameBox(d, v.Name);
        content.Children.Add(name);
        if (await d.ShowAsync() != ContentDialogResult.Primary || name.Text.Trim().Length == 0 || name.Text.Trim() == v.Name) return;
        model.RenameVault(v.AccountId, v.Id, name.Text);
    }

    /// <summary>Ask the server what leaving would do, then confirm with the CLI's warnings.</summary>
    public static void Leave(Model model, XamlRoot root, string account, string vault) => Run(model, async () =>
    {
        if (await model.LeaveCheck(account, vault) is not { } c) return;
        if (await Confirm(root, $"Leave {(c.Name == null ? "this vault" : Text.VaultName(c.Name))}?", Text.LeaveWarning(vault, c), "Leave vault"))
            model.Leave(account, vault, c.Name);
    });

    /// <summary>A click's async work, whose failure shows on the banner rather than ending the app.</summary>
    public static async void Run(Model model, Func<Task> work)
    {
        try { await work(); }
        catch (Exception e) { model.Show(e); }
    }

    /// <summary>The vault's actions for its owner (Rename) and for everyone but in the default vault (Leave).</summary>
    public static MenuFlyout? VaultActions(Model model, Func<XamlRoot> root, VaultInfo v)
    {
        var m = new MenuFlyout();
        if (v.Role == Role.Owner)
        {
            var rename = new MenuFlyoutItem { Text = "Rename vault…", Icon = new SymbolIcon(Symbol.Rename) };
            rename.Click += (_, _) => Run(model, () => Rename(model, root(), v));
            m.Items.Add(rename);
        }
        // Not the default vault: new items go there.
        if (!v.IsDefault)
        {
            var leave = new MenuFlyoutItem { Text = "Leave vault…", Foreground = P.Danger, Icon = new SymbolIcon(Symbol.LeaveChat) };
            leave.Click += (_, _) => Leave(model, root(), v.AccountId, v.Id);
            m.Items.Add(leave);
        }
        return m.Items.Count > 0 ? m : null;
    }

    /// <summary>Move to vault: the writable vaults of every account but the item's own. Null when none was chosen.</summary>
    public static async Task<VaultInfo?> Move(Model model, XamlRoot root, ItemRef r)
    {
        var targets = model.MoveTargets(r).ToList();
        var list = new ListView { SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true, MaxHeight = 360, MinWidth = 320 };
        AutomationProperties.SetName(list, "Vaults");
        foreach (var v in targets)
        {
            var account = model.Account(v.AccountId);
            var row = Row(12, Glyph(v.Members.Length > 1 ? "" : "", 16, P.Accent).Also(g => g.VerticalAlignment = VerticalAlignment.Center),
                Col(0, T(Text.VaultName(v.Name)), model.Accounts.Length > 1 && account != null ? Muted(AccountName(account), 12) : null));
            row.Tag = v;
            var item = new ListViewItem { Content = row, Tag = v, MinHeight = 48 };
            AutomationProperties.SetName(item, Text.VaultName(v.Name));
            list.Items.Add(item);
        }
        var d = Make(root, "Move to vault", targets.Count == 0 ? Muted("There's no other vault you can move it to.") : list, "");
        VaultInfo? chosen = null;
        list.ItemClick += (_, e) => { if (e.ClickedItem is FrameworkElement { Tag: VaultInfo v }) { chosen = v; d.Hide(); } };
        await d.ShowAsync();
        return chosen;
    }

    static readonly (ImportFormat Format, string Name)[] Formats =
        [(ImportFormat.OnePux, "1Password (.1pux)"), (ImportFormat.Bitwarden, "Bitwarden (.json)"), (ImportFormat.Csv, "CSV (Chrome, Edge, Firefox, Safari, others)"),
            (ImportFormat.Cxf, "Credential Exchange (.json)")];

    /// <summary>Import: the format and account, then the file.</summary>
    public static async Task Import(Model model, XamlRoot root)
    {
        var accounts = model.Accounts;
        if (accounts.Length == 0) return;
        var format = Choice("Format", Formats.Select(f => f.Name), 0);
        var account = accounts.Length > 1 ? Choice("Account", accounts.Select(AccountName), 0) : null;
        var into = Muted("", 12);
        // A Credential Exchange file goes into the default vault, as the other apps import one.
        void Into() => into.Text = Formats[format.SelectedIndex].Format == ImportFormat.Cxf ? "Items go into your default vault." : "Items go into vaults with the same names as in your old password manager.";
        format.SelectionChanged += (_, _) => Into();
        Into();
        var content = Col(12, format, account, into,
            Note("Export unencrypted from your old password manager, import here, then delete the export file."));
        content.MaxWidth = 420;
        if (await Make(root, "Import", content, "Choose file…").ShowAsync() != ContentDialogResult.Primary) return;
        var (f, a) = (Formats[format.SelectedIndex].Format, accounts[account?.SelectedIndex ?? 0].Id);
        if (await Files.Open(model) is string path) model.Import(a, f, path);
    }

    /// <summary>Export: every vault or one, as unencrypted Bitwarden JSON.</summary>
    public static async Task Export(Model model, XamlRoot root)
    {
        var vaults = model.Vaults.Where(v => v.Role != null).ToArray();
        if (model.Accounts.Length == 0) return;
        var choice = Choice("Export", vaults.Select(v => model.Accounts.Length > 1 && model.Account(v.AccountId) is { } a ? $"{Text.VaultName(v.Name)} ({a.Username})" : Text.VaultName(v.Name)).Prepend("Every vault"), 0);
        var locked = model.LockedAccounts.Select(k => k.Name).ToList();
        var lockedNote = locked.Count == 0 ? null : Muted($"Locked accounts aren't in it: {string.Join(", ", locked)}. Unlock them first to include them.", 12);
        choice.SelectionChanged += (_, _) => { if (lockedNote != null) lockedNote.Visibility = choice.SelectedIndex == 0 ? Visibility.Visible : Visibility.Collapsed; };
        var content = Col(12, choice,
            Muted("A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings.", 12),
            Note("The file isn't encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it."),
            lockedNote);
        content.MaxWidth = 420;
        if (await Make(root, "Export", content, "Save file…").ShowAsync() != ContentDialogResult.Primary) return;
        var v = choice.SelectedIndex > 0 ? vaults[choice.SelectedIndex - 1] : null;
        model.Export(v?.AccountId, v?.Id, () => Files.Save(model, "Plaintext export.json", "JSON"));
    }
}
