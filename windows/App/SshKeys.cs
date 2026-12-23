using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>SSH keys in items (DESIGN "SSH keys"): Generate key and Import key under a private key's field in the editor,
/// and on the item's page what its key gives beyond its fields, with Save private key….</summary>
static class SshKeys
{
    /// <summary>The two buttons; <paramref name="now"/> gives the field's private key, and <paramref name="put"/> takes
    /// that from when they were pressed and the new one, for <c>SshFill</c>. <paramref name="making"/>
    /// hears when a key starts (1) and stops (-1) being made: saving meanwhile would leave it out.</summary>
    public static UIElement Tools(Model model, Action<int> making, Func<string> now, Action<string, string> put)
    {
        var epoch = model.Epoch;
        void Put(string was, string key) { if (!model.Locked && model.Epoch == epoch) put(was, key); }
        var make = new DropDownButton { Content = L("Generate key"), CornerRadius = new CornerRadius(8), MinHeight = 36 };
        var menu = new MenuFlyout();
        foreach (var (name, kind) in new[] { (L("Ed25519 (recommended)"), SshKeyKind.Ed25519), ("RSA 3072", SshKeyKind.Rsa3072), ("RSA 4096", SshKeyKind.Rsa4096) })
        {
            var mi = new MenuFlyoutItem { Text = name };
            mi.Click += async (_, _) =>
            {
                Busy(make, L("Generating"), DateTime.UtcNow);
                making(1);
                var was = now();
                // RSA takes a second or more: off the window's thread, so the editor stays usable.
                try { Put(was, await Task.Run(() => Ffi.SshGenerate(kind))); }
                finally { making(-1); }
            };
            menu.Items.Add(mi);
        }
        make.Flyout = menu;
        var import = Secondary(L("Import key"), () => { });
        // An import is in place of what's there once it's done: a key being made may have come while its dialog was open.
        import.Click += async (_, _) => { if (await Import(import.XamlRoot, model, now()) is string key) Put(now(), key); };
        return Row(8, make, import);
    }

    /// <summary>Import key: a private key pasted or from its file, and its passphrase once it turns out to have one.
    /// <paramref name="now"/> is the field's: behind a passphrase, that's the one to open. Null when cancelled.</summary>
    static async Task<string?> Import(XamlRoot root, Model model, string now)
    {
        string? key = null, file = null;
        var busy = false;
        var paste = Field(L("Private key"), "", _ => { }, mono: true);
        paste.AcceptsReturn = true;
        paste.TextWrapping = TextWrapping.Wrap;
        paste.Height = 180;
        var error = SharingPage.ErrorText();
        var dialog = new ContentDialog
        {
            XamlRoot = root,
            Title = L("Import key"),
            PrimaryButtonText = L("Import"),
            CloseButtonText = L("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
            IsPrimaryButtonEnabled = false,
        }.Localized();
        PasswordBox pass = null!;
        StackPanel locked = null!;
        pass = Password(L("Passphrase"), "", _ => { }, () => _ = Read());
        locked = Col(6, pass, Muted(L("This key has a passphrase. Plaintext uses it once, to open the key, and doesn't keep it."), 12));
        locked.Visibility = Visibility.Collapsed;
        void Ready() => dialog.IsPrimaryButtonEnabled = !busy && (file ?? paste.Text).Trim().Length > 0;
        void StartOver() { locked.Visibility = Visibility.Collapsed; pass.Password = ""; }
        async Task Read()
        {
            if (busy) return;
            busy = true;
            error.Text = "";
            Ready();
            var (text, secret) = (file ?? paste.Text, locked.Visibility == Visibility.Visible ? pass.Password : "");
            // A passphrase is made slow to try.
            var r = await Task.Run(() => Ffi.SshImport(text, secret));
            busy = false;
            Ready();
            switch (r)
            {
                case SshImport.Key k:
                    key = k.PrivateKey;
                    dialog.Hide();
                    break;
                case SshImport.Passphrase p:
                    if (p.Wrong) error.Text = L("That isn't this key's passphrase.");
                    locked.Visibility = Visibility.Visible;
                    pass.Focus(FocusState.Programmatic);
                    break;
                case SshImport.Refused no:
                    error.Text = Lookup(no.Why);
                    break;
            }
        }
        paste.TextChanged += (_, _) =>
        {
            // Not when choosing a file empties it.
            if (paste.Text.Length > 0) { file = null; StartOver(); }
            Ready();
        };
        var choose = Secondary(L("Choose file…"), () => { });
        choose.HorizontalAlignment = HorizontalAlignment.Left;
        choose.Click += async (_, _) =>
        {
            if (busy || await Files.Open(model) is not { } path) return;
            try
            {
                // No key is this big: the rest of a wrong file isn't read.
                using var s = File.OpenRead(path);
                var bytes = new byte[1 << 20];
                file = System.Text.Encoding.UTF8.GetString(bytes, 0, await s.ReadAtLeastAsync(bytes, bytes.Length, throwOnEndOfStream: false));
            }
            catch (Exception x) when (x is IOException or UnauthorizedAccessException) { error.Text = L("Couldn’t read that file. Check that you can open it, then try again."); return; }
            paste.Text = "";
            StartOver();
            await Read();
        };
        dialog.PrimaryButtonClick += async (_, e) => { e.Cancel = true; await Read(); };
        dialog.Content = new ScrollViewer { Content = Col(12, Muted(L("Paste the private key, or choose its file.")), paste, choose, locked, error), MinWidth = 420 };
        if (Ffi.SshImport(now, "") is SshImport.Passphrase)
        {
            file = now;
            locked.Visibility = Visibility.Visible;
            dialog.Opened += (_, _) => pass.Focus(FocusState.Programmatic);
            Ready();
        }
        await dialog.ShowAsync();
        return key;
    }

    /// <summary>The public key and fingerprint worked out from an item's private key, where it has none, and the key as a
    /// file. Nothing for an item without a private key that can be read.</summary>
    public static Border? Rows(Model model, ItemData data, Func<string, string, UIElement> row)
    {
        if (Ffi.SshShown(data) is not { } k) return null;
        var col = Col(0);
        if (k.PublicKey is { } pub) col.Children.Add(row(L("Public key"), pub));
        if (k.Fingerprint is { } print) col.Children.Add(row(L("Fingerprint"), print));
        var save = Secondary(L("Save private key…"), () => { }, icon: Symbol.Save);
        save.HorizontalAlignment = HorizontalAlignment.Left;
        save.Margin = new Thickness(8);
        save.Click += async (_, _) =>
        {
            if (!await Confirm(save.XamlRoot, L("Save the private key as a file?"), L("The file has no passphrase, so anyone who opens it can use the key. The copy in Plaintext stays encrypted."), L("Save file…")) || model.Locked) return;
            if (Ffi.SshFile(data) is { } key && await Files.Save(model, k.FileName) is { } path) model.SaveKey(k.FileName, key, path);
        };
        col.Children.Add(save);
        return Card(col, 4);
    }
}
