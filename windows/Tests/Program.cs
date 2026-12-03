// End to end over real HTTP: the Windows app's Core as the window drives it, with Windows Hello, DPAPI and the
// clipboard replaced by stand-ins. Exits non-zero on the first failure.
using System.Security.Cryptography;
using System.Text;
using Plaintext;
using uniffi.plaintext_ffi;

var server = args[0];
var dir = args[1];
var hello = new FakeHello();
var clip = new FakeClipboard();
var m = new Model(dir, "test PC", new FakeProtector(), hello, clip) { HelloAvailable = true };
var failures = 0;
void Check(bool ok, string what) { Console.WriteLine((ok ? "ok   " : "FAIL ") + what); if (!ok) failures++; }
async Task Until(Func<bool> done, string what)
{
    for (var i = 0; i < 100 && !done(); i++) await Task.Delay(50);
    Check(done(), what);
}

// ----- Signup, the kit, Windows Hello -----
var info = Ffi.ServerInfo(server);
Check(info.Setup && info.First, "a fresh server asks for its setup code");
const string password = "correct horse battery staple";
var signup = await m.AddAccount(c => c.Signup(server, "alex", password, "setup-code"), r => (r.Account, r.SecretKey, r.Unlock));
Check(m.Onboarding && m.Known.Count == 1, "signup is remembered before the kit shows");
Check(m.Store.SecretKey(signup.Account.Id) == signup.SecretKey, "the Secret Key is kept on this PC");
var pdf = Kit.Pdf(signup.SecretKey, signup.Account.Server, "alex");
Check(Encoding.Latin1.GetString(pdf).StartsWith("%PDF-1.4") && PdfOffsetsOk(pdf), "the kit is a PDF with a valid cross-reference table");
Check(Encoding.Latin1.GetString(pdf).Contains("Emergency Kit") && Encoding.Latin1.GetString(pdf).Contains(signup.SecretKey), "the kit names itself and holds the Secret Key");
Check(await m.Call(c => c.SaveAccountLogin(signup.Account.Id, password, signup.SecretKey, pdf)), "the account's login is saved with the kit attached");
var culture = System.Globalization.CultureInfo.CurrentCulture;
System.Globalization.CultureInfo.CurrentCulture = new System.Globalization.CultureInfo("de-DE");
var german = Encoding.Latin1.GetString(Kit.Pdf(signup.SecretKey, signup.Account.Server, "alex"));
System.Globalization.CultureInfo.CurrentCulture = culture;
Check(!System.Text.RegularExpressions.Regex.IsMatch(german[german.IndexOf("stream")..german.IndexOf("endstream")], @"\d,\d"), "the kit's numbers don't take a comma-decimal locale's commas");
Check(Kit.AsText("A1-X", "https://s", "alex") == "Plaintext Emergency Kit\nServer: https://s\nUsername: alex\nSecret Key: A1-X", "the kit as text");
var kitCode = Ffi.DeviceCode(signup.Account.Server, "alex", signup.SecretKey);
Check(Qr.Read(QrPixels(kitCode, dark: false, clear: false), QrSide(kitCode), QrSide(kitCode)) == kitCode, "the kit's QR code reads back");
Check(Qr.Read(QrPixels(kitCode, dark: true, clear: false), QrSide(kitCode), QrSide(kitCode)) == kitCode, "light on dark too");
Check(Qr.Read(QrPixels(kitCode, dark: false, clear: true), QrSide(kitCode), QrSide(kitCode)) == kitCode, "and on a transparent background");
Check(Qr.Read(new byte[64 * 64 * 4], 64, 64) == null, "a picture without a code reads as none");
Check(Ffi.ParseDeviceCode(kitCode) is { Username: "alex" } d0 && d0.SecretKey == signup.SecretKey && d0.Server == signup.Account.Server, "and it signs in to that account");
var culture0 = System.Globalization.CultureInfo.CurrentCulture;
System.Globalization.CultureInfo.CurrentCulture = System.Globalization.CultureInfo.InvariantCulture;
Check(Text.Plan(new PlanInfo("trial", 1798545600, false, null)) == "Trial, until Dec 29, 2026" && Text.Plan(new PlanInfo("personal", 1798545600, true, null)) == "Personal, ended Dec 29, 2026"
    && Text.Plan(new PlanInfo("family", null, false, null)) == "Family", "a plan's name and date");
System.Globalization.CultureInfo.CurrentCulture = culture0;
Check(await m.Added(signup.Account, signup.Unlock, signup.SecretKey, useHello: true), "onboarding opens the account");
Check(!m.Locked && !m.Onboarding && hello.Prompts == 1, "turning on Windows Hello asked it once");
Check(m.Store.HasSession(signup.Account.Id), "the session is sealed for Windows Hello");
Check(m.Items.Any(i => i.Title.StartsWith("Plaintext")), "the account's own login is in the list");

// ----- The server's notice (test.sh sets one) -----
var notice = m.TakeNotice();
Check(notice?.Notice.Text == "Our terms change" && notice?.Notice.Url == "https://example.org/terms/", "the server's notice is offered");
Check(m.TakeNotice() == null, "only once in a run");
await m.DismissNotice(notice!.Value.Account.Id, notice.Value.Notice.Id);
await m.Call(c => { c.Sync(notice.Value.Account.Id); return true; });
Check(m.Core.Accounts().All(a => a.Notice == null), "dismissed, the server stops sending it");

// ----- Items -----
var target = m.NewItemTarget();
Check(target != null, "new items have a vault");
var (acct, vault) = target!.Value;
var data = Ffi.ItemTemplate("login") with { Title = "GitHub", Username = "alex@example.com", Password = GenOptions.For(m.Store, GenScope.Item, prefill: true), Urls = ["github.com"] };
var id = Ffi.NewItemId();
await m.Save(acct, vault, null, id, data);
var gh = new ItemRef(acct, vault, id);
Check(m.Items.Any(i => i.Id == id && i.HasPassword), "a new login shows in the list");
m.SetQuery("git");
Check(m.Items.Length == 1 && m.Items[0].Title == "GitHub", "search finds it");
m.SetQuery("");
m.CopyField(gh, "password");
Check(clip.Text == data.Password && clip.Sensitive, "copying the password marks it sensitive");
m.Store.ClipboardSeconds = 1;
m.CopyField(gh, "username");
Check(clip.Text == data.Username && !clip.Sensitive, "a username isn't sensitive");
m.Copy("secret", "Password");
await Until(() => clip.Text == null, "a copied secret is cleared after the set time");
Check(m.Toast?.Message == "Password copied", "a copy says so");
m.SetFlags(gh, favorite: true, archived: false);
await Until(() => m.Items.Any(i => i.Id == id && i.Favorite), "favorite");
m.SetFilter(new Filter.Favorites());
Check(m.Items.Length == 1, "the Favorites filter shows it");
m.SetFilter(new Filter.All());
m.Delete(gh, "GitHub");
await Until(() => m.Items.All(i => i.Id != id), "delete takes it out of the list");
Check(m.Toast?.Message == "Moved GitHub to Recently Deleted" && m.Toast.Undo != null, "the toast offers Undo");
m.SetFilter(new Filter.Trash());
Check(m.Items.Any(i => i.Id == id), "it's in Recently Deleted");
m.Toast!.Undo!();
await Until(() => m.Items.All(i => i.Id != id), "Undo restores it");
m.SetFilter(new Filter.All());
Check(m.Items.Any(i => i.Id == id), "back in the list");
await m.Save(acct, vault, id, id, m.Item(gh)! with { Password = "a new one" });
Check(m.Item(gh)!.PasswordHistory.Length == 1, "the old password is kept in its history");

// ----- Quick Access and Auto-Type -----
var ranked = AutoType.Rank(m.Core.Items(null, null, "", false), "alex/plaintext: GitHub - Google Chrome");
Check(ranked[0].Id == id && ranked.Count == m.Items.Length, "Quick Access puts the item named in the window's title first, and keeps the rest");
Check(AutoType.Rank(m.Core.Items(null, null, "", false), "GitHubber news - Google Chrome").Select(i => i.Id).SequenceEqual(m.Core.Items(null, null, "", false).Select(i => i.Id)), "only a whole word of the title counts");
Check(AutoType.Rank(m.Core.Items(null, null, "", false), "Untitled - Notepad").Select(i => i.Id).SequenceEqual(m.Core.Items(null, null, "", false).Select(i => i.Id)), "and the usual order when none is");
// A title of invisible characters (culture rules match them anywhere) is just never named by a window title.
await m.Save(acct, vault, null, Ffi.NewItemId(), Ffi.ItemTemplate("login") with { Title = "\u200B\u200B\u200B" });
Check(AutoType.Rank(m.Core.Items(null, null, "", false), "Mail - Inbox")[^1].Title.Length > 0, "an invisible title doesn't break the order");
Check(AutoType.Strokes("al", "pé😀").Select(k => k.Vk == 0 ? k.Char.ToString() : $"<{k.Vk}>").SequenceEqual(["a", "l", "<9>", "p", "é", "\ud83d", "\ude00"]),
    "Auto-Type types the username, Tab, then the password as characters, without Enter");
Check(AutoType.Strokes("", "a\r\nb\tc").Select(k => k.Vk).SequenceEqual([(ushort)0, AutoType.Enter, (ushort)0, AutoType.Tab, (ushort)0]), "a line break or tab in it presses the key, and a password alone has no Tab first");
Check(AutoType.Strokes("", "a\rb").Select(k => k.Vk).SequenceEqual([(ushort)0, AutoType.Enter, (ushort)0]), "so does a lone carriage return");
Check(AutoType.Strokes("alex", "").Count == 4, "a username alone has no Tab after it");

// ----- Lock and unlock -----
// "Lock immediately" locks on switching to another app, which is how a copied secret gets pasted: it stays until its time is up.
m.Store.AutoLockMinutes = 0;
m.Copy("pasted elsewhere", "Password");
m.Backgrounded();
Check(m.Locked && clip.Text == "pasted elsewhere", "switching apps with Lock immediately keeps a copied secret on the clipboard");
await Until(() => clip.Text == null, "until its time is up");
m.Copy("pasted elsewhere", "Password");
m.Backgrounded();
m.Lock();
Check(clip.Text == null, "and a lock after that (Windows locking) clears it");
m.Store.AutoLockMinutes = 10;
m.Lock();
Check(m.Locked && m.Accounts.Length == 0 && m.Items.Length == 0, "lock empties the window");
await m.UnlockWithHello();
Check(!m.Locked && m.Items.Any(i => i.Id == id), "Windows Hello opens it again");
Check(hello.Prompts == 2, "with one prompt");
m.Lock();
try { await m.Unlock(m.Known[0], "wrong"); Check(false, "a wrong password fails"); }
catch (PlaintextException.WrongPassword) { Check(m.Locked, "a wrong password fails"); }
await m.Unlock(m.Known[0], password);
Check(!m.Locked, "the password opens it");
Check(hello.Prompts == 2, "and doesn't ask Windows Hello, which still has its session");

// ----- Settings → the account -----
var me = m.Known[0];
var devices = await m.Call(c => c.Sessions(me.Id));
Check(devices.Count(x => x.Current) == 1 && devices.Length >= 2, "Devices lists this PC's sessions, with this one marked");
var shown = await m.DeviceCode(me.Id);
Check(shown == kitCode, "Add a device shows the same code as the kit, after Windows Hello");
hello.Refuse = true;
Check(await m.DeviceCode(me.Id) == null, "and nothing when Windows Hello doesn't confirm it's you");
hello.Refuse = false;
const string password2 = "a different horse battery staple";
try { await m.ChangePassword(me.Id, "wrong", password2); Check(false, "changing the password needs the current one"); }
catch (PlaintextException.WrongPassword) { Check(true, "changing the password needs the current one"); }
await m.ChangePassword(me.Id, password, password2);
m.Lock();
await m.UnlockWithHello();
Check(!m.Locked, "Windows Hello still opens it after the password changed (the server ended its session, so this one took its place)");
m.Lock();
try { await m.Unlock(me, password); Check(false, "the old password no longer opens it"); }
catch (PlaintextException.WrongPassword) { Check(true, "the old password no longer opens it"); }
await m.Unlock(me, password2);
Check(!m.Locked, "the new one does");
await m.ChangePassword(me.Id, password2, password);
Check(!m.Locked, "and back again");
m.Lock();
await m.Unlock(me, password);
hello.Refuse = true;
await m.ChangePassword(me.Id, password, password2);
Check(!m.Store.HasSession(me.Id), "a change Windows Hello doesn't confirm still goes through, and drops the session the server ended");
hello.Refuse = false;
await m.ChangePassword(me.Id, password2, password);
m.Lock();
await m.Unlock(me, password);
Check(!m.Locked && m.Store.HasSession(me.Id), "and the next password unlock seals it again");
m.Lock();
hello.Reset();
await m.UnlockWithHello();
Check(m.Locked && m.Banner?.Contains("set up again") == true, "a reset Windows Hello asks for the password once");
Check(!m.Store.AnySession(), "and its old sessions are gone");
await m.Unlock(m.Known[0], password);
Check(!m.Locked && m.Store.HasSession(m.Known[0].Id), "the password turns it back on");
m.Lock();
await m.UnlockWithHello();
Check(!m.Locked, "with the new key");
m.Lock();
m.Store.SetRaw("session." + m.Known[0].Id, "not base64!");
await m.UnlockWithHello();
Check(m.Locked && !m.Store.HasSession(m.Known[0].Id) && m.Banner?.Contains("couldn't open with Windows Hello") == true, "a damaged Windows Hello session is dropped, with a note");
await m.Unlock(m.Known[0], password);
Check(!m.Locked && m.Store.HasSession(m.Known[0].Id), "and the password seals it again");

// ----- Settings -----
m.HelloChanged(false);
await Until(() => !m.Running.Contains(Model.HelloWork), "turning Windows Hello off");
Check(!m.Store.AnySession() && hello.Deleted, "forgets the sessions and the key");
var g = GenOptions.Load(m.Store, GenScope.Item) with { Kind = GenKind.Pin, PinLength = 8 };
g.Save(m.Store, GenScope.Item);
Check(GenOptions.Load(m.Store, GenScope.Item).PinLength == 8, "the generator remembers its settings");
Check(!GenOptions.For(m.Store, GenScope.Item, prefill: true).All(char.IsDigit), "a new login never starts with a PIN");
Check(GenOptions.Load(m.Store, GenScope.Account).Kind == GenKind.Words, "an account password starts on words");

// ----- Store -----
var s2 = new Store(dir, new FakeProtector());
Check(s2.Known.Count == 1 && s2.SecretKey(m.Known[0].Id) == signup.SecretKey, "what's kept survives a restart");
var u = new UnlockData("token", [1, 2], [3, 4]);
var key = RandomNumberGenerator.GetBytes(32);
s2.SaveSession(m.Known[0].Id, u, key);
Check(s2.Session(m.Known[0].Id, key)!.AccountKey.SequenceEqual(u.AccountKey), "a sealed session opens with its key");
try { s2.Session(m.Known[0].Id, RandomNumberGenerator.GetBytes(32)); Check(false, "another key doesn't open it"); }
catch (CryptographicException) { Check(true, "another key doesn't open it"); }

var settingsDir = Path.Combine(dir, "settings");
Directory.CreateDirectory(settingsDir);
File.WriteAllText(Path.Combine(settingsDir, "plaintext.json"), "{\"hideFromCapture\":false,\"autoLockMinutes\":5}");
var s3 = new Store(settingsDir, new FakeProtector());
Check(!s3.HideFromCapture && s3.AutoLockMinutes == 5 && s3.ClipboardSeconds == 90, "settings read back from the file, with defaults for the rest");
File.WriteAllText(Path.Combine(settingsDir, "plaintext.json"), "{\"sk.x\":\"sealed\",");
var s4 = new Store(settingsDir, new FakeProtector());
s4.AutoLockMinutes = 1;
Check(Directory.GetFiles(settingsDir, "plaintext.json.damaged-*").Select(File.ReadAllText).SingleOrDefault() == "{\"sk.x\":\"sealed\",",
    "a file that doesn't parse is moved aside, not overwritten");
Check(s4.MovedAside?.Contains(".damaged-") == true, "and says where it went");

// A settings write that fails (a full disk) right after signup: the account is kept in memory and the kit step still shows.
var dir2 = Path.Combine(dir, "full");
var m2 = new Model(dir2, "test PC", new FakeProtector(), new FakeHello(), new FakeClipboard());
Directory.CreateDirectory(Path.Combine(dir2, "plaintext.json.tmp")); // where every write goes first
m2.Remember(signup.Account, signup.SecretKey, signup.Unlock);
Check(m2.Known.Count == 1 && m2.Banner?.Contains("couldn't store the Secret Key") == true, "a failed write after signup warns instead of throwing");
Check(m2.Store.SecretKey(signup.Account.Id) == signup.SecretKey, "and the Secret Key is still at hand for the kit");
Directory.Delete(Path.Combine(dir2, "plaintext.json.tmp"));
m2.Store.AutoLockMinutes = 3;
var s5 = new Store(dir2, new FakeProtector());
Check(s5.Known.Count == 1 && s5.SecretKey(signup.Account.Id) == signup.SecretKey, "the next write that works saves them");

// ----- Sign out -----
// A Windows Hello that fails (not a cancel) doesn't keep a locked account from signing out on another PC.
var hello3 = new FakeHello();
var m3 = new Model(Path.Combine(dir, "third"), "test PC 3", new FakeProtector(), hello3, new FakeClipboard()) { HelloAvailable = true };
var login = await m3.AddAccount(c => c.Login(server, signup.SecretKey, password), r => (r.Account, signup.SecretKey, (UnlockData?)r.Unlock));
Check(await m3.Added(login.Account, login.Unlock, signup.SecretKey, useHello: true) && m3.Store.AnySession(), "signed in on another PC with Windows Hello");
// Listed first, a session another Windows Hello key sealed doesn't pass for a reset: the next one still opens.
var ghost = new KnownAccount("00112233445566778899aabbccddeeff", login.Account.Server, "ghost");
m3.Lock();
var s3b = new Store(Path.Combine(dir, "third"), new FakeProtector());
s3b.Known = [ghost, .. s3b.Known];
s3b.SaveSession(ghost.Id, new UnlockData("token", [1, 2], [3, 4]), RandomNumberGenerator.GetBytes(32));
var m3b = new Model(Path.Combine(dir, "third"), "test PC 3", new FakeProtector(), hello3, new FakeClipboard()) { HelloAvailable = true };
Check(m3b.Known[0] == ghost, "the other key's session comes first");
await m3b.UnlockWithHello();
Check(!m3b.Locked && m3b.Store.HasSession(login.Account.Id) && !m3b.Store.HasSession(ghost.Id) && m3b.Banner?.Contains("ghost@") == true
    && m3b.Banner.Contains("couldn't open with Windows Hello"), "a session another key sealed is dropped alone, with a note");
m3b.Lock();
m3 = m3b;
hello3.Fail = true;
Directory.CreateDirectory(Path.Combine(dir, "third", "plaintext.json.tmp")); // and a failed write: still signed out, with a note
await m3.SignOut(login.Account.Id);
Check(m3.Banner?.Contains("couldn't save that it signed out") == true, "a sign-out the PC couldn't save says so");
Directory.Delete(Path.Combine(dir, "third", "plaintext.json.tmp"));
Check(m3.Known.All(k => k.Id != login.Account.Id) && m3.Store.SecretKey(login.Account.Id) == null && hello3.Prompts == 3, "a failing Windows Hello still lets a locked account sign out");

m.HelloChanged(true);
await Until(() => !m.Running.Contains(Model.HelloWork) && m.Store.AnySession(), "Windows Hello on again");
var signedOut = m.Known[0];
m.Lock();
var held = m.Store.Session(signedOut.Id, hello.Current)!;
var asked = hello.Prompts;
await m.SignOut(signedOut.Id);
Check(m.Known.Count == 0 && m.Locked, "signing out of the last account brings back first run");
Check(hello.Prompts == asked + 1, "a locked account's sign-out asks Windows Hello once");
try { await m.Call(c => c.Resume(signedOut.Server, held)); Check(false, "and ends its Windows Hello session on the server"); }
catch (PlaintextException.SignedOut) { Check(true, "and ends its Windows Hello session on the server"); }
Check(m.Store.SecretKey(signup.Account.Id) == null, "and forgets its Secret Key");

Console.WriteLine(failures == 0 ? "All passed" : $"{failures} failed");
return failures == 0 ? 0 : 1;

/// <summary>The QR code QRCoder draws (as the kit and Add a device do), as BGRA pixels at 4 per module.</summary>
static int QrSide(string text) => QrMatrix(text).Count * 4;

static List<System.Collections.BitArray> QrMatrix(string text)
{
    using var gen = new QRCoder.QRCodeGenerator();
    return gen.CreateQrCode(text, QRCoder.QRCodeGenerator.ECCLevel.M).ModuleMatrix;
}

static byte[] QrPixels(string text, bool dark, bool clear)
{
    var m = QrMatrix(text);
    var side = m.Count * 4;
    var px = new byte[side * side * 4];
    for (var y = 0; y < side; y++)
        for (var x = 0; x < side; x++)
        {
            var on = m[y / 4][x / 4] != dark;
            var p = (y * side + x) * 4;
            // Premultiplied: a clear pixel is all zeros.
            if (clear && !on) continue;
            px[p] = px[p + 1] = px[p + 2] = on ? (byte)0 : (byte)255;
            px[p + 3] = 255;
        }
    return px;
}

static bool PdfOffsetsOk(byte[] pdf)
{
    var s = Encoding.Latin1.GetString(pdf);
    var xref = int.Parse(s[(s.LastIndexOf("startxref\n") + 10)..].Split('\n')[0]);
    if (!s[xref..].StartsWith("xref")) return false;
    var lines = s[xref..].Split('\n');
    var count = int.Parse(lines[1].Split(' ')[1]);
    for (var i = 1; i < count; i++)
        if (!s[int.Parse(lines[2 + i][..10])..].StartsWith($"{i} 0 obj")) return false;
    return true;
}

sealed class FakeHello : IHello
{
    byte[] key = RandomNumberGenerator.GetBytes(32);
    public int Prompts;
    public bool Deleted;
    public bool Fail;
    public Task<byte[]?> Key(bool create)
    {
        Prompts++;
        return Fail ? throw new InvalidOperationException("Windows Hello broke.") : Task.FromResult(Refuse ? null : (byte[]?)key.Clone());
    }
    public bool Refuse;
    public Task<bool> Confirm(string message) => Task.FromResult(!Refuse);
    public Task Delete() { Deleted = true; return Task.CompletedTask; }
    public void Reset() => key = RandomNumberGenerator.GetBytes(32);
    public byte[] Current => (byte[])key.Clone();
}

sealed class FakeClipboard : IClipboard
{
    public string? Text;
    public bool Sensitive;
    public void Copy(string text, bool sensitive) { Text = text; Sensitive = sensitive; }
    public void ClearIfOurs() => Text = null;
}

sealed class FakeProtector : IProtector
{
    public byte[] Protect(byte[] data) => [.. data.Reverse()];
    public byte[] Unprotect(byte[] data) => [.. data.Reverse()];
}
