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
        p.FileTypeChoices.Add(type ?? (ext.Length > 0 ? Lf("{type} file", ("type", ext.TrimStart('.').ToUpperInvariant())) : L("File")), [ext.Length > 0 ? ext : "."]);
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

    public static string NotOpened => L("Plaintext opens only documents, pictures and media itself. Save this file instead, and open it from there only if you trust it.");

    /// <summary>Open a decrypted attachment in its app.</summary>
    public static async void Launch(Model model, string path)
    {
        try
        {
            var file = await Windows.Storage.StorageFile.GetFileFromPathAsync(path);
            if (await Windows.System.Launcher.LaunchFileAsync(file)) return;
        }
        catch (Exception) { }
        model.Say(Lf("Windows didn't open {name}. Save it instead, then open it from there.", ("name", Path.GetFileName(path))));
    }
}

/// <summary>The dialogs for vaults, moving items, import and export.</summary>
static class Dialogs
{
    static ContentDialog Make(XamlRoot root, string title, UIElement content, string primary) => new ContentDialog()
    {
        XamlRoot = root,
        Title = title,
        Content = content,
        PrimaryButtonText = primary,
        CloseButtonText = L("Cancel"),
        DefaultButton = ContentDialogButton.Primary,
    }.Localized();

    static TextBox NameBox(ContentDialog d, string value)
    {
        var t = new TextBox { Header = L("Name"), Text = value, CornerRadius = new CornerRadius(8), MinWidth = 320 };
        d.IsPrimaryButtonEnabled = value.Trim().Length > 0;
        t.TextChanged += (_, _) => d.IsPrimaryButtonEnabled = t.Text.Trim().Length > 0;
        t.Loaded += (_, _) => { t.Focus(FocusState.Programmatic); t.SelectAll(); };
        return t;
    }

    static ComboBox Choice(string? header, IEnumerable<string> names, int selected)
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
        var d = Make(root, L("New vault"), content, L("Create"));
        var name = NameBox(d, "");
        content.Children.Add(name);
        var account = accounts.Length > 1 ? Choice(L("Account"), accounts.Select(AccountName), Array.FindIndex(accounts, a => a.Id == (model.Filter as Filter.Vault)?.Account)) : null;
        if (account != null) content.Children.Add(account);
        if (await d.ShowAsync() != ContentDialogResult.Primary || name.Text.Trim().Length == 0) return;
        model.CreateVault(accounts[account?.SelectedIndex ?? 0].Id, name.Text);
    }

    /// <summary>A name for something new (the editor's Add section); null when cancelled.</summary>
    public static async Task<string?> AskName(XamlRoot root, string title, string go, string value = "")
    {
        var content = Col(12);
        var d = Make(root, title, content, go);
        var name = NameBox(d, value);
        content.Children.Add(name);
        return await d.ShowAsync() == ContentDialogResult.Primary && name.Text.Trim().Length > 0 ? name.Text.Trim() : null;
    }

    public static async Task Rename(Model model, XamlRoot root, VaultInfo v)
    {
        var content = Col(12);
        var d = Make(root, L("Rename vault"), content, L("Save"));
        var name = NameBox(d, v.Name);
        content.Children.Add(name);
        if (await d.ShowAsync() != ContentDialogResult.Primary || name.Text.Trim().Length == 0 || name.Text.Trim() == v.Name) return;
        model.RenameVault(v.AccountId, v.Id, name.Text);
    }

    /// <summary>Ask the server what leaving would do, then confirm with the CLI's warnings.</summary>
    public static void Leave(Model model, XamlRoot root, string account, string vault) => Run(model, async () =>
    {
        if (await model.LeaveCheck(account, vault) is not { } c) return;
        var deletes = Text.Deletes(c);
        var title = (c.Name, deletes) switch
        {
            (null, true) => L("Delete this vault?"),
            (null, false) => L("Leave this vault?"),
            ({ } n, true) => Lf("Delete {name}?", ("name", Text.VaultName(n))),
            ({ } n, false) => Lf("Leave {vault}?", ("vault", Text.VaultName(n))),
        };
        if (await Confirm(root, title, Text.LeaveWarning(vault, c), deletes ? L("Delete vault") : L("Leave vault")))
            model.Leave(account, vault, c.Name, deletes);
    });

    /// <summary>The banner's Review…: the changes this PC can't send to a vault any more, and what dropping them means.</summary>
    public static void ReviewUnsent(Model model, XamlRoot root, string account, string vault) => Run(model, async () =>
    {
        if (await model.UnsentChanges(account, vault) is not { } c) return;
        if (await Confirm(root, Lf("Drop changes to {name}?", ("name", Text.VaultName(c.Name))), Text.UnsentText(c), L("Drop changes")))
            model.DiscardChanges(account, vault);
    });

    /// <summary>A click's async work, whose failure shows on the banner rather than ending the app.</summary>
    public static async void Run(Model model, Func<Task> work)
    {
        try { await work(); }
        catch (Exception e) { model.Show(e); }
    }

    /// <summary>The vault's actions for its owner (Rename) and for everyone but in the default vault (Leave, or Delete where nobody else is).</summary>
    public static MenuFlyout? VaultActions(Model model, Func<XamlRoot> root, VaultInfo v)
    {
        var m = new MenuFlyout();
        if (v.Role == Role.Owner)
        {
            var rename = new MenuFlyoutItem { Text = L("Rename vault…"), Icon = new SymbolIcon(Symbol.Rename) };
            rename.Click += (_, _) => Run(model, () => Rename(model, root(), v));
            m.Items.Add(rename);
        }
        // Not the default vault: new items go there.
        if (!v.IsDefault)
        {
            var alone = v.Members.Length == 1;
            var leave = new MenuFlyoutItem { Text = alone ? L("Delete vault…") : L("Leave vault…"), Foreground = P.Danger, Icon = new SymbolIcon(alone ? Symbol.Delete : Symbol.LeaveChat) };
            leave.Click += (_, _) => Leave(model, root(), v.AccountId, v.Id);
            m.Items.Add(leave);
        }
        return m.Items.Count > 0 ? m : null;
    }

    /// <summary>A tag's menu in the sidebar (and over its list): rename or remove it on every item that has it (UI.md "Desktop sidebar").</summary>
    public static MenuFlyout TagActions(Model model, Func<XamlRoot> root, string tag)
    {
        var m = new MenuFlyout();
        var rename = new MenuFlyoutItem { Text = L("Rename tag…"), Icon = new SymbolIcon(Symbol.Rename) };
        rename.Click += (_, _) => Run(model, async () =>
        {
            if (await AskName(root(), L("Rename tag"), L("Rename"), tag) is { } to && to != tag) model.Retag(tag, to);
        });
        m.Items.Add(rename);
        var remove = new MenuFlyoutItem { Text = L("Remove tag…"), Foreground = P.Danger, Icon = new SymbolIcon(Symbol.Delete) };
        remove.Click += (_, _) => Run(model, async () =>
        {
            if (await Confirm(root(), Lf("Remove the tag “{tag}”?", ("tag", tag)), L("It comes off every item that has it. Each item keeps its earlier version in its history."), L("Remove tag"))) model.Retag(tag, null);
        });
        m.Items.Add(remove);
        return m;
    }

    /// <summary>Move to vault: the writable vaults of every account but the item's own. Null when none was chosen.</summary>
    public static Task<VaultInfo?> Move(Model model, XamlRoot root, ItemRef r) => Move(model, root, new[] { r });

    /// <summary>Move to vault for one item, or several (the list's selection): every vault you can write to, in any account.</summary>
    public static async Task<VaultInfo?> Move(Model model, XamlRoot root, IReadOnlyList<ItemRef> refs)
    {
        var targets = model.MoveTargets(refs).ToList();
        var list = new ListView { SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true, MaxHeight = 360, MinWidth = 320 };
        AutomationProperties.SetName(list, L("Vaults"));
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
        var one = refs.Count == 1;
        var d = Make(root, L("Move to vault"), Col(12, one ? null : Muted(Lf("Move {n} items to:", ("n", refs.Count))),
            targets.Count == 0 ? Muted(one ? L("There’s no other vault you can move it to.") : L("There's no vault you can move them to.")) : list), "");
        VaultInfo? chosen = null;
        list.ItemClick += (_, e) => { if (e.ClickedItem is FrameworkElement { Tag: VaultInfo v }) { chosen = v; d.Hide(); } };
        await d.ShowAsync();
        return chosen;
    }

    /// <summary>Merge… (UI.md "Merging") for a group of copies or the list's selection: which one to keep, asked first, with who would see something new in its vault.</summary>
    public static async Task Merge(Model model, XamlRoot root, IReadOnlyList<ItemRef> refs, Action<ItemRef>? after = null)
    {
        if (model.MergePreview(refs) is not { } p) return;
        string About(ItemSummary i) => string.Join(" · ", new[]
        {
            i.Subtitle, Text.VaultName(i.VaultName), model.Accounts.Length > 1 && model.Account(i.AccountId) is { } a ? AccountName(a) : "",
            Lf("Changed {date}", ("date", Text.Day(i.Updated / 1000))),
        }.Where(x => x.Length > 0));
        var choice = new RadioButtons { Header = L("Which one do you want to keep?") };
        foreach (var r in p.Rows) choice.Items.Add(new RadioButton { Content = Col(0, T(Text.Untitled(r.Item.Title)), Muted(About(r.Item), 12)) }.Also(b => AutomationProperties.SetName(b, $"{Text.Untitled(r.Item.Title)}, {About(r.Item)}")));
        var readers = T("").Also(t => AutomationProperties.SetLiveSetting(t, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite));
        MergeRow Kept() => p.Rows[Math.Max(0, choice.SelectedIndex)];
        choice.SelectionChanged += (_, _) =>
        {
            var k = Kept();
            readers.Visibility = k.Readers.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            readers.Text = Lf("It stays in {vault}, so these people and agents will see everything in it: {names}", ("vault", Text.VaultName(k.Item.VaultName)), ("names", string.Join(", ", k.Readers)));
        };
        choice.SelectedIndex = 0;
        var d = Make(root, Lf("Merge {n} items into one?", ("n", p.Rows.Length)), new ScrollViewer
        {
            Content = Col(12, choice, readers, Muted(L("It gets everything the others have that it doesn’t. The others go to Recently Deleted.")),
                p.PasswordsDiffer ? Muted(L("Their passwords are different. The one you keep stays in use, and the others go to its password history.")) : null),
        }, L("Merge"));
        if (await d.ShowAsync() == ContentDialogResult.Primary) model.Merge(p.Rows.Select(r => r.Item).Where(i => i != Kept().Item).ToArray(), Kept().Item, after);
    }

    /// <summary>
    /// Several items moved to <paramref name="to"/> at once (<see cref="Model.MoveMany"/>), with progress by step. Close
    /// leaves it running, and a toast says how it went; open, it ends with what moved and the ones that couldn't.
    /// </summary>
    public static async Task MoveMany(Model model, XamlRoot root, IReadOnlyList<ItemRef> refs, VaultInfo to)
    {
        if (model.Running.Contains(Model.MovingMany)) { model.Flash(L("Still moving the last items")); return; }
        var name = Text.VaultName((model.Vault(to.AccountId, to.Id) ?? to).Name);
        var status = T("", 14);
        AutomationProperties.SetLiveSetting(status, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        var bar = new ProgressBar { IsIndeterminate = true, Maximum = 1 };
        var failures = Col(6);
        var d = new ContentDialog { XamlRoot = root, Title = L("Move to vault"), Content = Col(12, status, bar, failures), CloseButtonText = L("Close") }.Localized();
        var (closed, ended) = (false, false);
        d.Closed += (_, _) => closed = true;
        var queue = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread();
        void Show(MoveStep step, int n)
        {
            if (ended) return;
            bar.IsIndeterminate = step is not MoveStep.Files;
            status.Text = step switch
            {
                MoveStep.Files f => Lf("Re-encrypting attachments for {name} ({done} of {total})…", ("name", name), ("done", f.Done + 1), ("total", f.Total)),
                MoveStep.Copying => Lf("Copying {n} items to {name}…", ("n", n), ("name", name)),
                MoveStep.Removing => L("Removing them from where they were…"),
                _ => Lf("Checking {n} items…", ("n", n)),
            };
            if (step is MoveStep.Files files) bar.Value = (double)files.Done / Math.Max(1UL, files.Total);
        }
        _ = d.ShowAsync();
        var outcome = await model.MoveMany(refs, to, (s, n) => queue.TryEnqueue(() => Show(s, n)));
        ended = true;
        // Locked meanwhile (the lock closed it, and the unlock says how it went), or another batch still running.
        if (outcome is not { } o) { if (!closed) d.Hide(); return; }
        var (moved, skipped, failed) = (o.Moved, o.Skipped, o.Failed);
        if (closed)
        {
            // Closed meanwhile: said where it can be seen.
            if (moved > 0) model.Flash(Lf("Moved {n} items to {name}", ("n", moved), ("name", name)));
            if (failed.Length > 0) model.Say(Lf("{n} items couldn't be moved to {name}: {failures}", ("n", failed.Length), ("name", name), ("failures", string.Join("; ", failed))));
            return;
        }
        bar.IsIndeterminate = false;
        bar.Value = 1;
        // Whole sentences, one after another.
        var text = moved == 0 && failed.Length == 0 ? Lf("They were all in {name} already.", ("name", name)) : Lf("Moved {n} items to {name}.", ("n", moved), ("name", name));
        if (skipped > 0 && (moved > 0 || failed.Length > 0)) text += " " + Lf("{n} items were already there.", ("n", skipped));
        if (failed.Length > 0) text += " " + Lf("{n} items couldn't be moved:", ("n", failed.Length));
        status.Text = text;
        foreach (var f in failed) failures.Children.Add(T(f, 13, P.Danger));
        d.CloseButtonText = L("Done");
        d.DefaultButton = ContentDialogButton.Close;
    }

    static readonly (ImportFormat Format, string Name)[] Formats =
        [(ImportFormat.OnePux, "1Password (.1pux)"), (ImportFormat.Bitwarden, "Bitwarden (.json, .zip)"), (ImportFormat.Csv, L("CSV (Chrome, Edge, Firefox, Safari, others)")),
            (ImportFormat.Cxf, L("Credential Exchange (.json)"))];


    /// <summary>
    /// Import, in one dialog (UI.md "Import on Linux"): the format (and account), then the file; what's in it and where
    /// it goes, before anything is written; a bar while it imports, which asks before it stops; and what it did. Only one
    /// ContentDialog can be up, so each step replaces the last in it, the Stop question too.
    /// </summary>
    public static async Task Import(Model model, XamlRoot root)
    {
        var accounts = model.Accounts;
        if (accounts.Length == 0) return;
        if (model.Importing) { model.Flash(L("Still importing the last file")); return; }
        // Into starts on the vault Import was pressed from (the one in view), when it takes items.
        var shown = model.Filter as Filter.Vault;
        var format = Choice(L("Format"), Formats.Select(f => f.Name), 0);
        // The account of the vault in view, even one only viewed.
        var account = accounts.Length > 1 ? Choice(L("Account"), accounts.Select(AccountName), Array.FindIndex(accounts, a => a.Id == shown?.Account)) : null;
        var error = SharingPage.ErrorText();
        var first = Col(12, format, account,
            Muted(L("Plaintext reads the file first and shows what's in it before importing anything. From KeePass or KeePassXC, export a CSV file."), 12),
            Note(L("Export unencrypted from your old password manager, import here, then delete the export file.")), error);
        var d = Make(root, L("Import"), Step(first), L("Choose file…"));
        // 0 the file, 1 what's in it, 2 importing, 3 what it did.
        var step = 0;
        var open = true;
        d.Closed += (_, _) => open = false;
        Action? primary = null;
        Action? closing = null;
        d.PrimaryButtonClick += (_, e) => { e.Cancel = true; primary?.Invoke(); };
        // While it imports, closing asks first. A lock or closing the window to the notification area closes it, and the
        // import goes on: its end shows as a toast, or on the banner.
        d.Closing += (_, e) => { if (step == 2 && !model.Locked && MainWindow.Instance.AppWindow.IsVisible) { e.Cancel = true; closing?.Invoke(); } };

        void Report(ImportResult? r, string? err, ImportFormat f, List<ImportDestination> outs)
        {
            step = 3;
            var body = Col(12);
            if (r is { Stopped: true })
            {
                var total = outs.Aggregate(0UL, (n, o) => n + o.Items);
                body.Children.Add(T(Lf("Stopped after {done} of {n} items", ("done", L10n.Grouped(r.Items)), ("n", total)), 20, semibold: true));
                body.Children.Add(T(Imports.Stopped(r.Items, outs.Where(o => o.To == ImportTo.New).Select(o => o.Name).ToArray())));
            }
            else if (r != null)
            {
                body.Children.Add(T(Lf("Imported {n} items.", ("n", r.Items)), 20, semibold: true));
                foreach (var o in outs)
                {
                    // After a failed upload the warning below says which attachments are missing, so no counts of them here.
                    var what = r.Skipped > 0 ? Lf("{n} items", ("n", o.Items)) : Imports.Counts(o.Items, o.Attachments, o.Bytes);
                    body.Children.Add(Col(0, T(o.Name), Muted(o.To == ImportTo.New ? $"{what} · {L10n.Lower(L("New vault"))}" : what, 12)));
                }
                if (f == ImportFormat.OnePux) body.Children.Add(Muted(L("1Password’s export file doesn’t include passkeys. The Plaintext apps on iPhone, iPad and Android can take them straight from 1Password; otherwise create new ones on the sites where you used them."), 12));
            }
            else
            {
                body.Children.Add(T(L("Couldn't import"), 20, semibold: true));
                body.Children.Add(T(err ?? ""));
            }
            if (r?.Warning != null) body.Children.Add(Note(Lookup(r.Warning)));
            Show(L("Import"), body, "", L("Done"), ContentDialogButton.Close);
        }

        void Start(string a, ImportFormat f, string path, VaultInfo? to, List<ImportDestination> outs, bool makes, bool attachments)
        {
            step = 2;
            var status = T(makes ? L("Making vaults…") : L("Importing…"), semibold: true);
            var bar = new ProgressBar { Maximum = 1, MinHeight = 6 };
            AutomationProperties.SetName(bar, L("Importing…"));
            var running = Col(12, status, bar, Muted(L("Keep Plaintext open until it's done."), 12));
            var watch = new ImportWatch();
            void Progress() => Show(L("Import"), running, "", watch.Stopping ? "" : L("Stop importing"));
            var asking = false;
            void Ask()
            {
                // Stopping already: it ends after the item it's on.
                if (watch.Stopping) return;
                asking = true;
                closing = () => { asking = false; closing = Ask; primary = null; Progress(); }; // Keep importing
                primary = () =>
                {
                    watch.Stop();
                    asking = false;
                    status.Text = L("Stopping after this item…");
                    closing = primary = null;
                    Progress();
                };
                Show(L("Stop importing?"), T(L("It stops after the item it's on. What it imported by then stays in your vaults, so importing this file again would add those items twice.")), L("Stop"), L("Keep importing"), ContentDialogButton.Close);
            }
            closing = Ask;
            primary = null;
            Progress();
            stopQuestion = () => { if (!open) return false; if (!asking) closing?.Invoke(); return true; };
            // The bar follows the import ten times a second, while it runs.
            var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(100) };
            timer.Tick += (_, _) =>
            {
                if (!open) { timer.Stop(); return; }
                if (watch.Step is not { } s) return;
                bar.Value = Imports.Fraction(s, makes, attachments);
                status.Text = watch.Stopping ? L("Stopping after this item…") : Imports.Status(s);
            };
            timer.Start();
            model.Import(a, f, path, to?.Id, watch, (r, err) =>
            {
                timer.Stop();
                closing = primary = null;
                stopQuestion = null;
                if (!open) return false;
                Report(r, err, f, outs);
                return true;
            });
        }

        void Summary(string a, ImportFormat f, string path, ImportPart[] parts, string? start, string? viewOnly)
        {
            step = 1;
            var vaults = model.Vaults.Where(v => v.AccountId == a && v.Role is Role r && r != Role.Reader).ToArray();
            var (items, files, bytes) = parts.Aggregate((0UL, 0UL, 0UL), (t, p) => (t.Item1 + p.Items, t.Item2 + p.Attachments, t.Item3 + p.Bytes));
            var body = Col(12, T(Lf("{counts} in {file}", ("counts", Imports.Counts(items, files, bytes)), ("file", Path.GetFileName(path))), semibold: true));
            var named = parts.Any(Imports.Named);
            var made = Imports.NewVaults(parts);
            var firstVault = Math.Max(0, Array.FindIndex(vaults, v => v.Id == start) is var i && i >= 0 ? i : Array.FindIndex(vaults, v => v.IsDefault));
            var into = Choice(named ? null : L("Into"), vaults.Select(v => Text.VaultName(v.Name)), firstVault);
            var group = "import" + Environment.TickCount64;
            var same = new RadioButton { GroupName = group, IsChecked = true, Content = Col(2, T(L("Vaults with the same names")), made.Length == 0 ? null : Muted(Lf("Makes {names}", ("names", Imports.AndList(made))), 12)) };
            var other = new RadioButton { GroupName = group, Content = T(L("Put everything into")) };
            var rows = parts.Select(p => Muted("", 12)).ToArray();
            if (named)
            {
                for (var k = 0; k < parts.Length; k++) body.Children.Add(Col(0, T(parts[k].Name.Length == 0 ? L("Without a vault") : parts[k].Name), rows[k]));
                body.Children.Add(Label(L("Where it goes")).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
                body.Children.Add(same);
                body.Children.Add(other);
                body.Children.Add(into.Also(c => { c.Margin = new Thickness(28, 0, 0, 0); AutomationProperties.SetName(c, L("Put everything into")); }));
                // Picking a vault picks that choice too.
                into.SelectionChanged += (_, _) => other.IsChecked = true;
            }
            else
            {
                body.Children.Add(into);
                if (viewOnly != null)
                {
                    var name = Text.VaultName(viewOnly);
                    body.Children.Add(Muted(vaults.Length > firstVault ? Lf("You can only view {name}, so Into starts on {vault}.", ("name", name), ("vault", Text.VaultName(vaults[firstVault].Name)))
                        : Lf("You can only view {name}, so Into starts on your default vault.", ("name", name)), 12));
                }
            }
            // The chosen vault, when everything goes into one.
            VaultInfo? Chosen() => named && same.IsChecked == true ? null : vaults.ElementAtOrDefault(into.SelectedIndex);
            (string, ImportTo) Dest(ImportPart p) => (Chosen(), p.Vault) switch
            {
                ({ } v, _) => (Text.VaultName(v.Name), ImportTo.Have),
                (null, { } id) => (model.Vault(a, id) is { } v ? Text.VaultName(v.Name) : L("your vault"), ImportTo.Have),
                (null, null) when !Imports.Named(p) => (L("Your default vault"), ImportTo.Default),
                _ => (p.Name, ImportTo.New),
            };
            void Refresh()
            {
                for (var k = 0; k < parts.Length; k++) { var (n, to) = Dest(parts[k]); rows[k].Text = Imports.Goes(parts[k], n, to); }
                var c = Chosen();
                d.PrimaryButtonText = Imports.Button(c == null ? made.Length : 0, c == null ? null : Text.VaultName(c.Name));
            }
            same.Checked += (_, _) => Refresh();
            other.Checked += (_, _) => Refresh();
            into.SelectionChanged += (_, _) => Refresh();
            primary = () =>
            {
                if (model.Importing) { model.Flash(L("Still importing the last file")); return; }
                var to = Chosen();
                Start(a, f, path, to, Imports.Gather(parts, Dest), to == null && made.Length > 0, files > 0);
            };
            Show(L("Import"), body, "", L("Cancel"));
            Refresh();
            d.IsPrimaryButtonEnabled = vaults.Length > 0;
        }

        // Each step in place of the last, with its buttons ("" hides one).
        void Show(string title, UIElement content, string yes, string no, ContentDialogButton def = ContentDialogButton.Primary)
        {
            d.Title = title;
            d.Content = Step(content);
            d.PrimaryButtonText = yes;
            d.CloseButtonText = no;
            d.IsPrimaryButtonEnabled = true;
            d.DefaultButton = def;
        }

        primary = async () =>
        {
            var (f, a) = (Formats[format.SelectedIndex].Format, accounts[account?.SelectedIndex ?? 0].Id);
            var start = shown != null && shown.Account == a && model.CanWrite(a, shown.Id) ? shown.Id : null;
            var viewOnly = shown != null && shown.Account == a && start == null ? model.Vault(a, shown.Id)?.Name : null;
            var e = model.Epoch;
            d.IsPrimaryButtonEnabled = false;
            error.Text = "";
            try
            {
                // Not after a lock meanwhile.
                if (await Files.Open(model) is not string path || model.Epoch != e) return;
                d.PrimaryButtonText = L("Reading");
                var parts = await model.ImportPreview(a, f, path);
                if (model.Epoch != e || !open) return;
                Summary(a, f, path, parts, start, viewOnly);
            }
            catch (Exception x) { error.Text = Text.Error(x); }
            finally
            {
                if (step == 0) { d.PrimaryButtonText = L("Choose file…"); d.IsPrimaryButtonEnabled = true; }
            }
        };
        await d.ShowAsync();
    }

    /// <summary>While the Import dialog imports: ask it whether to stop (false when it's gone, closed by a lock).</summary>
    static Func<bool>? stopQuestion;

    /// <summary>Closing the window for real mid-import asks first, in the Import dialog: true when it's asking (or stopping).</summary>
    public static bool AskStopImport() => stopQuestion?.Invoke() == true;

    /// <summary>A step of the Import dialog: as wide as the first, scrolling when a file has many vaults. The bar's step
    /// goes back in after the Stop question, so it leaves its old place first.</summary>
    static ScrollViewer Step(UIElement content) => new() { Content = content.Detach().Also(c => c.MaxWidth = 420), MinWidth = 360, MaxHeight = 480 };

    /// <summary>Export: every vault or one, as unencrypted Bitwarden JSON.</summary>
    public static async Task Export(Model model, XamlRoot root)
    {
        var vaults = model.Vaults.Where(v => v.Role != null).ToArray();
        if (model.Accounts.Length == 0) return;
        var choice = Choice(L("Export"), vaults.Select(v => model.Accounts.Length > 1 && model.Account(v.AccountId) is { } a ? $"{Text.VaultName(v.Name)} ({a.Username})" : Text.VaultName(v.Name)).Prepend(L("Every vault")), 0);
        var locked = model.LockedAccounts.Select(k => k.Name).ToList();
        var lockedNote = locked.Count == 0 ? null : Muted(Lf("Locked accounts aren't in it: {names}. Unlock them first to include them.", ("names", string.Join(", ", locked))), 12);
        choice.SelectionChanged += (_, _) => { if (lockedNote != null) lockedNote.Visibility = choice.SelectedIndex == 0 ? Visibility.Visible : Visibility.Collapsed; };
        var content = Col(12, choice,
            Muted(L("A Bitwarden JSON file, which most password managers can import. It leaves out attachments, passkeys, tags, password history, earlier versions and vault names. Archived items come out like the rest, and cards, identities and other kinds become logins that keep their fields but not their section headings."), 12),
            Note(L("The file isn't encrypted: anyone who opens it can read every password in it. Import it where you need it, then delete it.")),
            lockedNote);
        content.MaxWidth = 420;
        if (await Make(root, L("Export"), content, L("Save file…"))
.ShowAsync() != ContentDialogResult.Primary) return;
        var v = choice.SelectedIndex > 0 ? vaults[choice.SelectedIndex - 1] : null;
        model.Export(v?.AccountId, v?.Id, () => Files.Save(model, "Plaintext export.json", "JSON"));
    }
}
