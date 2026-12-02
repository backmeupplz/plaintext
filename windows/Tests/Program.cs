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
Check(await m.Added(signup.Account, signup.Unlock, signup.SecretKey, useHello: true), "onboarding opens the account");
Check(!m.Locked && !m.Onboarding && hello.Prompts == 1, "turning on Windows Hello asked it once");
Check(m.Store.HasSession(signup.Account.Id), "the session is sealed for Windows Hello");
Check(m.Items.Any(i => i.Title.StartsWith("Plaintext")), "the account's own login is in the list");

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

// ----- Lock and unlock -----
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

// ----- Sign out -----
await m.SignOut(m.Known[0].Id);
Check(m.Known.Count == 0 && m.Locked, "signing out of the last account brings back first run");
Check(m.Store.SecretKey(signup.Account.Id) == null, "and forgets its Secret Key");

Console.WriteLine(failures == 0 ? "All passed" : $"{failures} failed");
return failures == 0 ? 0 : 1;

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
    public Task<byte[]?> Key(bool create) { Prompts++; return Task.FromResult<byte[]?>((byte[])key.Clone()); }
    public Task<bool> Confirm(string message) => Task.FromResult(true);
    public Task Delete() { Deleted = true; return Task.CompletedTask; }
    public void Reset() => key = RandomNumberGenerator.GetBytes(32);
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
