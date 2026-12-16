// End to end over real HTTP: the Windows app's Core as the window drives it, with Windows Hello, DPAPI and the
// clipboard replaced by stand-ins. Exits non-zero on the first failure.
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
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
// ZXing's finder misses about 1 in 250 of these, whatever the colours: the pure pass reads them.
var qrCodes = new List<string> { "plaintext:device:alex:A1-73ERNDB-Y3M07AZ-NM9KPPY-25CS5S9:http://127.0.0.1:54119", "plaintext:device:alex:A1-9VJRN97-RR1XC6R-XESB1XQ-48XC826:http://127.0.0.1:4059" };
for (var i = 0; i < 300; i++)
    qrCodes.Add($"plaintext:device:alex:A1-{string.Join('-', Enumerable.Range(0, 4).Select(_ => RandomNumberGenerator.GetString("0123456789ABCDEFGHJKMNPQRSTVWXYZ", 7)))}:http://127.0.0.1:{RandomNumberGenerator.GetInt32(1024, 65536)}");
var qrMissed = qrCodes.Where(c => new[] { (false, false), (true, false), (false, true) }.Any(v => Qr.Read(QrPixels(c, v.Item1, v.Item2), QrSide(c), QrSide(c)) != c)).ToList();
Check(qrMissed.Count == 0, $"every kit code reads back, the ones ZXing's finder misses too{(qrMissed.Count > 0 ? ": " + string.Join(", ", qrMissed) : "")}");
Check(Ffi.ParseDeviceCode(kitCode) is { Username: "alex" } d0 && d0.SecretKey == signup.SecretKey && d0.Server == signup.Account.Server, "and it signs in to that account");
var culture0 = System.Globalization.CultureInfo.CurrentCulture;
System.Globalization.CultureInfo.CurrentCulture = System.Globalization.CultureInfo.InvariantCulture;
Check(Text.Plan(new PlanInfo("trial", 1798545600, false, null, null, null, Array.Empty<string>(), Array.Empty<string>(), "", "")) == "Trial, until Dec 29, 2026" && Text.Plan(new PlanInfo("personal", 1798545600, true, null, null, null, Array.Empty<string>(), Array.Empty<string>(), "", "")) == "Personal, ended Dec 29, 2026"
    && Text.Plan(new PlanInfo("family", null, false, null, null, null, Array.Empty<string>(), Array.Empty<string>(), "", "")) == "Family", "a plan's name and date");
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
// Delete reloads the list before it sets the toast, so the toast can land a moment later.
await Until(() => m.Toast?.Message == "Moved GitHub to Recently Deleted" && m.Toast.Undo != null, "the toast offers Undo");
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

// ----- Paired programs: the browser extension's host and the CLI -----
var prompts = new FakePrompts();
var clients = new Clients(m, prompts);
Clients.Wait = TimeSpan.FromSeconds(1);
JsonObject Ask(object msg) => clients.Answer(JsonSerializer.SerializeToNode(msg)).GetAwaiter().GetResult();
string? Err(JsonObject r) => r["error"]?["name"]?.GetValue<string>();
var chrome = new { id = new string('a', 32), secret = new string('b', 64) };
string? nonce = null;
// As the CLI and the extension pair: start (the app shows its prompt and answers with its nonce), then wait for the answer.
JsonObject Pair(string name, object client, string kind = "browser")
{
    var r = Ask(new { action = "pairStart", name, kind, client });
    if (r["ok"] is not JsonObject ok) return r;
    nonce = ok["nonce"]!.GetValue<string>();
    return Ask(new { action = "pairWait", client });
}
Check(Clients.Code("ab", "cd") == "9560 4847", "the pairing code matches the CLI's and the extension's");
Check(Err(Ask(new { action = "pair", name = "Chrome", client = chrome })) == "refused" && prompts.Asked.Count == 0, "the pairing from before the app's nonce, whose code another program could match, is refused unasked");
Check(Err(Ask(new { action = "status" })) == "unpaired" && Err(Ask(new { action = "list", client = chrome })) == "unpaired", "an unpaired program gets nothing, not even the accounts");
prompts.Yes = false;
Check(Err(Pair("Chrome\n", chrome)) == "refused" && clients.Paired.Count == 0, "declining the pairing pairs nothing");
prompts.Yes = true;
Check(Pair("Chrome\n", chrome)["ok"]?.GetValue<bool>() == true, "pairing asks the person");
Check(nonce!.Length == 32 && prompts.Asked[^1] == "Chrome: " + Clients.Code(chrome.secret, nonce) && clients.Paired.Single().Name == "Chrome", "showing the name, cleaned, and the code made with the app's nonce");
Check(clients.Paired.Single().Sig?.StartsWith(acct + "=") == true, "signed under the open account");
var tray = new { id = new string('7', 32), secret = new string('8', 64) };
prompts.During = m.Lock;
Check(Pair("Chrome", tray)["ok"]?.GetValue<bool>() == true && clients.Paired.Any(p => p.Id == tray.id), "the app locking as the pairing prompt closes (its window going back to the notification area, with Auto-lock: Immediately) still pairs: it signed first");
prompts.During = null;
await m.UnlockWithHello();
clients.Remove(tray.id);
Check(!m.Store.Raw("pairedClients")!.Contains(chrome.secret), "the secret itself isn't kept");
Check(Err(Ask(new { action = "status", client = new { chrome.id, secret = new string('c', 64) } })) == "unpaired", "a wrong secret gets nothing");
var st = Ask(new { action = "status", client = chrome })["ok"]!;
Check(st["native"]!.GetValue<bool>() && st["accounts"]!.AsArray().All(a => a!["unlocked"]!.GetValue<bool>()), "a paired browser sees the accounts, unlocked as the app is");
var askedBefore = prompts.Asked.Count;
Check(Ask(new { action = "list", client = chrome })["ok"] != null && prompts.Asked.Count == askedBefore, "and reads them with no prompt of its own");
m.Store.AutoLockMinutes = 0;
var beforeImmediate = prompts.Asked.Count;
Check(Err(Ask(new { action = "unlock", client = chrome })) == "refused" && prompts.Asked.Count == beforeImmediate, "with Auto-lock: Immediately (switching to the browser locks the app) it says so instead of asking");
m.Store.AutoLockMinutes = 10;
var askedNow = prompts.Asked.Count;
Check(Ask(new { action = "unlock", client = chrome })["ok"]!.AsArray().Count == m.Accounts.Length && prompts.Asked.Count == askedNow, "its Unlock asks nothing while the app is unlocked");
var shownBefore = prompts.Shown;
Check(Ask(new { action = "open", client = chrome })["ok"]!.GetValue<bool>() && prompts.Shown == shownBefore + 1, "the popup's Open Plaintext brings the window forward");
Check(Err(Ask(new { action = "open", client = new { chrome.id, secret = new string('c', 64) } })) == "unpaired" && prompts.Shown == shownBefore + 1, "but not for a program that isn't paired");
var rows = Ask(new { action = "list", page = "https://github.com/login", query = "", client = chrome })["ok"]!["rows"]!.AsArray();
Check(rows[0]!["id"]!.GetValue<string>() == id && rows[0]!["here"]!.GetValue<bool>() && rows.Count == m.Items.Length, "the list puts the page's logins first");
var fillr = Ask(new { action = "fill", key = acct, vault, id, page = "https://github.com/login", client = chrome })["ok"]!;
Check(fillr["password"]!.GetValue<string>() == m.Item(gh)!.Password, "it fills the page's login");
Check(Err(Ask(new { action = "fill", key = acct, vault, id, page = "https://github.com.evil.example/", client = chrome })) != null, "but not on another site");
Check(Ask(new { action = "item", key = acct, vault, id, client = chrome })["ok"]!["username"]!.GetValue<string>() == data.Username, "and shows the item");
Pair("Chrome", chrome);
Check(Ask(new { action = "list", client = chrome })["ok"] != null, "paired again under the same id, its new pairing is checked and it reads");
var cli = new { id = new string('1', 32), secret = new string('2', 64) };
Check(Err(Ask(new { action = "list", client = cli })) == "unpaired", "each program pairs on its own");
Pair("Chrome", cli, "cli");
Check(clients.Paired.Single(p => p.Id == cli.id).Name == "Plaintext CLI", "a CLI pairing can't name itself after a browser");
Check(Err(Ask(new { action = "session", server = m.Known[0].Server, username = m.Known[0].Username, client = chrome })) != null, "a browser never gets a session");
Check(Err(Ask(new { action = "list", client = cli })) == "refused" && Err(Ask(new { action = "unlock", client = cli })) == "refused", "and the CLI never reads items");
Check(Err(Ask(new { action = "session", server = "https://nowhere.example", username = "alex", client = cli })) == "not_found", "the CLI gets no session for an account the app doesn't have");
askedNow = prompts.Asked.Count;
var sess = Ask(new { action = "session", server = m.Known[0].Server + "/", username = m.Known[0].Username, client = cli })["ok"]!;
var mine = await m.Call(c => c.UnlockData(m.Known[0].Id));
Check(sess["token"]!.GetValue<string>() == mine.Token && sess["account_key"]!.GetValue<string>() == Convert.ToHexStringLower(mine.AccountKey), "the CLI gets the app's session of its account");
Ask(new { action = "session", server = m.Known[0].Server, username = m.Known[0].Username, client = cli });
Check(prompts.Asked.Count == askedNow + 2 && prompts.Asked[^1].Contains("Plaintext CLI"), "asking each time, naming it");
prompts.During = () => clients.Remove(cli.id);
Check(Err(Ask(new { action = "session", server = m.Known[0].Server, username = m.Known[0].Username, client = cli })) == "unpaired", "removed while its prompt is up, it gets nothing");
prompts.During = null;
Pair("Plaintext CLI", cli, "cli");
prompts.During = m.Lock;
Check(Err(Ask(new { action = "session", server = m.Known[0].Server, username = m.Known[0].Username, client = cli })) == "locked", "the app locking while the prompt is up hands nothing over");
prompts.During = null;
await m.UnlockWithHello();
Check(Ask(new { action = "lock", client = cli })["ok"]!.GetValue<bool>() && !m.Locked, "the CLI's lock leaves the app as it is");
Check(Ask(new { action = "lock", client = chrome })["ok"]!.GetValue<bool>() && m.Locked && Err(Ask(new { action = "list", client = chrome })) == "locked", "a browser's lock locks the app, as the browser is unlocked whenever the app is");
await m.UnlockWithHello();
Check(Ask(new { action = "list", client = chrome })["ok"] != null, "and the app's next unlock unlocks it again");
m.Lock();
Check(Err(Ask(new { action = "list", client = chrome })) == "locked", "the app's lock locks every program");
Check(Err(Ask(new { action = "unlock", client = chrome })) == "locked" && prompts.Shown > 0, "unlocking while the app is locked brings up its window, and gives up after a while");
var shownLocked = prompts.Shown;
Check(Err(Pair("Chrome", new { id = new string('5', 32), secret = new string('6', 64) })) == "locked" && prompts.Shown > shownLocked && clients.Paired.Count == 2, "pairing brings up the window to unlock first, as it's signed under the open accounts");
await m.UnlockWithHello();
// Another program of this user writes plaintext.json: a pairing of its own named Chrome, and Chrome's with its secret's hash swapped in.
var planted = new { id = new string('3', 32), secret = new string('4', 64) };
var plantedHash = Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(planted.secret)));
var real = clients.Paired.Single(p => p.Id == chrome.id);
m.Store.SetRaw("pairedClients", JsonSerializer.Serialize(clients.Paired.Append(new Paired(planted.id, "Chrome", plantedHash, 0)).ToArray()));
Check(Err(Ask(new { action = "unlock", client = planted })) == "unpaired" && clients.Paired.All(p => p.Id != planted.id), "a pairing another program wrote is refused at unlock, and removed");
m.Store.SetRaw("pairedClients", JsonSerializer.Serialize(clients.Paired.Select(p => p.Id == chrome.id ? p with { Hash = plantedHash } : p).ToArray()));
Check(Err(Ask(new { action = "unlock", client = new { chrome.id, planted.secret } })) == "unpaired" && clients.Paired.All(p => p.Id != chrome.id), "and so is a signed one with another secret's hash");
m.Store.SetRaw("pairedClients", JsonSerializer.Serialize(clients.Paired.Append(real).ToArray()));
m.Lock();
clients.Remove(chrome.id);
Check(Err(Ask(new { action = "status", client = chrome })) == "unpaired" && clients.Paired.Count == 1, "removed in Settings, it gets nothing");
Check(Ask(new { action = "unpair", client = cli })["ok"]!.GetValue<bool>() && clients.Paired.Count == 0, "a program can unpair itself");
await m.UnlockWithHello();

// ----- The Emergency Kit in Settings asks Windows Hello first, as Show the code does -----
hello.Refuse = true;
Check(!await m.ConfirmKit(), "Windows Hello saying no gives no kit");
hello.Refuse = false;
Check(await m.ConfirmKit(), "saying yes gives it");
m.HelloAvailable = false;
Check(await m.ConfirmKit(), "and without Windows Hello it isn't asked");
m.HelloAvailable = true;

// ----- Signing in by showing a code (the Sign in step's "Show a code to scan") -----
using (var newApp = new PlaintextApp(Directory.CreateDirectory(Path.Combine(dir, "new-pc")).FullName, "a new PC"))
using (var newPc = newApp.StartPairing(server))
{
    var scannedCode = m.Core.PairingRequest(acct, newPc.Code());
    Check(scannedCode.Device() == "a new PC", "a phone scanning the code sees which device asks");
    hello.Refuse = true;
    Check(!await m.AnswerPairing(acct, scannedCode), "Windows Hello saying no sends nothing");
    hello.Refuse = false;
    Check(await m.AnswerPairing(acct, scannedCode), "Windows Hello saying yes signs it in");
    Check(newPc.Wait() is { Username: "alex" } got && got.SecretKey == signup.SecretKey && got.Server == signup.Account.Server, "the new PC gets the server, username and Secret Key");
    try { newPc.Wait(); Check(false, "and the code can't be used again"); }
    catch (PlaintextException.Invalid e) { Check(e.Message.Contains("expired"), "and the code can't be used again"); }
}

// ----- A session the server ended -----
// Windows Hello opens from this PC's copies without asking the server; the sync right after finds the session ended.
await Until(() => !m.Syncing, "the unlock's own sync is done");
var elsewhere = new PlaintextApp(Directory.CreateDirectory(Path.Combine(dir, "elsewhere")).FullName, "another PC");
elsewhere.Login(server, signup.SecretKey, password);
elsewhere.EndSession(acct, m.Store.HelloSessionId(acct)!);
m.Lock();
var openedEnded = false;
void SawOpen() { if (!m.Locked) openedEnded = true; }
m.Changed += SawOpen;
await m.UnlockWithHello();
Check(openedEnded, "Windows Hello opens a session the server ended from this PC's copies");
await Until(() => m.Locked && !m.Syncing && m.Banner?.StartsWith("alex@") == true, "and the sync after it finds the session ended, naming the account");
Check(m.Banner!.Contains("was signed out") && !m.Store.HasSession(acct), "and drops its Windows Hello session");
m.Changed -= SawOpen;
elsewhere.Lock(false); // its session stays: Devices below lists it
await m.Unlock(m.Known[0], password);
Check(!m.Locked && m.Store.HasSession(acct), "the password signs in again");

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

// ----- Vaults, moving, attachments, import and export, Watchtower -----
m.CreateVault(acct, "Work");
await Until(() => m.Vaults.Any(v => v.Name == "Work"), "a new vault");
var work = m.Vaults.First(v => v.Name == "Work");
Check(m.Filter is Filter.Vault { Id: var shownVault } && shownVault == work.Id, "and it's what the list shows");
m.RenameVault(acct, work.Id, "Office");
await Until(() => m.Vault(acct, work.Id)?.Name == "Office", "renaming it");
var doc = new ItemRef(acct, vault, Ffi.NewItemId());
await m.Save(acct, vault, null, doc.Item, Ffi.ItemTemplate("note") with { Title = "Lease", Notes = "Deposit 1200", ConcealNotes = true });
Check(m.Item(doc)?.ConcealNotes == true, "hidden notes stay hidden through a save");
Check(m.MoveTargets(doc).Any(v => v.Id == work.Id) && m.MoveTargets(doc).All(v => v.Id != vault), "Move offers the other vault, not its own");
ItemRef? moved = null;
m.Move(doc, work, r => moved = r);
await Until(() => !m.Running.Contains("move/" + doc.Key), "moving an item");
Check(m.Item(doc) == null, "it's gone from its vault");
Check(moved != null && m.Item(moved)?.Title == "Lease" && m.Toast?.Message == "Moved to Office", "and in the other one");
Check(m.Item(moved!)?.ConcealNotes == true, "with its notes still hidden");
doc = moved!;

var plain = Path.Combine(dir, "lease.txt");
File.WriteAllText(plain, "signed in March");
m.Attach(doc, plain);
await Until(() => m.Item(doc)?.Files.Length == 1, "attaching a file");
var file = m.Item(doc)!.Files[0];
Check(file.Name == "lease.txt" && m.Toast?.Message == "Attached lease.txt", "named after it");
string? opened = null;
m.OpenFile(doc, file, p => opened = p);
await Until(() => opened != null, "opening it");
Check(opened!.StartsWith(m.OpenDir) && File.ReadAllText(opened) == "signed in March", "decrypts it into Plaintext's folder for opened files");
Check(File.GetAttributes(opened).HasFlag(FileAttributes.ReadOnly), "read-only, so no edit is saved where the next wipe deletes it");
var savedTo = Path.Combine(dir, "saved.txt");
m.SaveFile(doc, file, savedTo);
await Until(() => File.Exists(savedTo) && !m.Running.Contains("save/" + file.Id), "saving it");
Check(File.ReadAllText(savedTo) == "signed in March", "with its contents");
var huge = Path.Combine(dir, "huge.bin");
using (var fs = File.Create(huge)) fs.SetLength(Model.MaxFile + 1);
m.Attach(doc, huge);
await Until(() => !m.Running.Contains("attach/" + doc.Key), "a file over 64 MB");
Check(m.Banner?.Contains("64 MB") == true && m.Item(doc)!.Files.Length == 1, "is refused before it's read");
m.DismissBanner();
using (var fs = File.Create(huge)) fs.SetLength(Model.MaxFile);
m.Attach(doc, huge);
for (var i = 0; i < 1200 && m.Running.Contains("attach/" + doc.Key); i++) await Task.Delay(100); // sealing 64 MB in a debug build takes a while
Check(m.Banner == null && m.Item(doc)!.Files.Length == 2, "fits the server's limit once sealed");
m.RemoveFile(doc, m.Item(doc)!.Files.First(f => f.Name == "huge.bin"));
await Until(() => m.Item(doc)?.Files.Length == 1, "removing it");
m.Store.AutoLockMinutes = 0;
m.Backgrounded(); // switching to the app that opens it locks Plaintext, but leaves the file for that app
Check(m.Locked && File.Exists(opened), "locking on switching apps keeps an opened attachment");
m.Lock();
Check(!Directory.Exists(m.OpenDir), "a lock after that (Windows locking) wipes it");
await m.Unlock(m.Known[0], password);
opened = null;
m.OpenFile(doc, file, p => opened = p);
await Until(() => opened != null, "opening it again");
m.KeepOpened = TimeSpan.FromMilliseconds(300);
m.Backgrounded();
Check(m.Locked && File.Exists(opened), "switching apps keeps it for a while");
await Until(() => !Directory.Exists(m.OpenDir), "then wipes it even if nobody comes back to Plaintext");
m.Store.AutoLockMinutes = 10;
await m.Unlock(m.Known[0], password);
m.RemoveFile(doc, file);
await Until(() => m.Item(doc)?.Files.Length == 0, "removing the attachment");
Check(Text.FileName("../a:b.txt") == ".._a_b.txt" && Text.FileName("CON.txt") == "_CON.txt" && Text.FileName("nul") == "_nul"
    && Text.FileName("report. ") == "report" && Text.FileName("invoice\u202Efdp.exe") == "invoicefdp.exe" && Text.FileName(" ") == "attachment" && Text.FileName(new string('x', 300) + ".pdf") is { Length: 100 } longName && longName.EndsWith(".pdf"),
    "attachment names become safe Windows file names");

var export = Path.Combine(dir, "export.json");
m.Export(acct, null, () => Task.FromResult<string?>(export));
await Until(() => !m.Running.Contains("export"), "exporting");
Check(File.ReadAllText(export).Contains("GitHub") && m.Toast?.Message == "Exported", "the export has the items");
var dropped = Path.Combine(dir, "dropped.json");
m.Export(acct, null, () => { File.WriteAllBytes(dropped, []); m.Lock(); return Task.FromResult<string?>(dropped); }); // the Save dialog may make the file
await Until(() => !m.Running.Contains("export"), "an export locked while its Save dialog is open");
Check(!File.Exists(dropped), "writes nothing");
await m.Unlock(m.Known[0], password);
var count = m.Core.Items(null, null, "", false).Length;
m.Import(acct, ImportFormat.Bitwarden, export);
await Until(() => !m.Running.Contains("import"), "importing it");
Check(m.Core.Items(null, null, "", false).Length > count && m.Toast?.Message.StartsWith("Imported ") == true && m.Banner == null, "brings the items back in");
m.Import(acct, ImportFormat.Bitwarden, export);
m.Lock();
await Until(() => !m.Running.Contains("import"), "an import cut short by a lock");
// Locked while the file is read, nothing is sent and nothing said; once sent, the lock screen says what happened.
Check(m.Banner == null || m.Banner.Contains("locked during the import") || m.Banner.Contains("before it locked"), "never shows an error for it");
m.DismissBanner();
await m.Unlock(m.Known[0], password);

await m.Save(acct, vault, null, Ffi.NewItemId(), Ffi.ItemTemplate("login") with { Title = "Forum", Password = "password1" });
var weak = new ItemRef(acct, vault, Ffi.NewItemId());
await m.Save(acct, vault, null, weak.Item, Ffi.ItemTemplate("login") with { Title = "Shop", Password = "password1", Urls = ["http://shop.example"] });
var w = m.Watch.FirstOrDefault(x => x.Id == weak.Item);
Check(w != null && w.Findings.Contains(Finding.Weak) && w.Findings.Contains(Finding.Reused) && w.Findings.Contains(Finding.Unsecured) && w.ReusedWith == 1, "Watchtower finds a weak, reused password on an http site");
ItemData? editing = null;
m.ChangePassword(weak, d => editing = d);
await Until(() => editing != null, "Change");
Check(editing!.Password != "password1" && m.Item(weak)!.Password == "password1" && m.Item(weak)!.PasswordHistory.Any(p => p.Password == editing.Password),
    "keeps a new password in the item's history before the editor opens with it");

m.SetFilter(new Filter.Vault(acct, work.Id));
var check = await m.LeaveCheck(acct, work.Id);
Check(check?.Name == "Office" && Text.LeaveWarning(work.Id, check).Contains("deleted with everything in it"), "leaving asks first, saying what goes");
m.Leave(acct, work.Id, check!.Name);
await Until(() => m.Vault(acct, work.Id) == null, "leaving the vault");
// The toast comes after the reload that drops the vault, so wait for it rather than check it once.
await Until(() => m.Filter is Filter.All && m.Toast?.Message == "Left Office" && m.Item(doc) == null, "the list goes back to all items, without its items");

// ----- Passkeys (the Windows provider's CTAP2 messages) -----
// Requests as Windows 11 25H2 sent them to the plugin on a test PC.
var mc = Ctap.ParseMakeCredential(Convert.FromHexString("A5015820D8A9C0D3BB6693D04405A190C1101BA121881742F9F2FF83892080D820C3C42F02A26269646B776562617574686E2E696F646E616D656B576562417574686E2E696F03A36269645818616C6963652D363339333138333939393734363333333333646E616D656B77313331342D616C6963656B646973706C61794E616D656B77313331342D616C6963650481A263616C672664747970656A7075626C69632D6B657907A262726BF5627576F5"));
Check(mc.RpId == "webauthn.io" && mc.RpName == "WebAuthn.io" && mc.UserName == "w1314-alice" && Encoding.UTF8.GetString(mc.UserId) == "alice-639318399974633333"
    && mc.ClientDataHash.Length == 32 && mc.Es256 && mc.Exclude.Count == 0, "Windows' authenticatorMakeCredential parses");
var excluded = Ctap.ParseMakeCredential(Convert.FromHexString("A6015820D86C820D661DE3949A8DA760DBA7BDFAE4A9EE7052AF83C08F806DB15C1D798802A26269646B776562617574686E2E696F646E616D656B576562417574686E2E696F03A36269645818616C6963652D363339333138343334363038313637393334646E616D656B77313331342D616C6963656B646973706C61794E616D656B77313331342D616C6963650481A263616C672664747970656A7075626C69632D6B65790581A2626964507E607F54D863AA8F2EB4D126A49A5B1864747970656A7075626C69632D6B657907A262726BF5627576F5"));
Check(excluded.Exclude.Count == 1 && Convert.ToHexString(excluded.Exclude[0]) == "7E607F54D863AA8F2EB4D126A49A5B18", "with its exclude list");
var ga = Ctap.ParseGetAssertion(Convert.FromHexString("A4016B776562617574686E2E696F02582023FB7E4CA4B352B27BB4DBB2B1A3653901F2D4E9C8C194BCC638B554961CA5490381A262696450D208F5139F6CD9901CFAF92272F347B564747970656A7075626C69632D6B657905A2627570F5627576F5"));
Check(ga.RpId == "webauthn.io" && ga.ClientDataHash.Length == 32 && ga.Allow.Count == 1 && Convert.ToHexString(ga.Allow[0]) == "D208F5139F6CD9901CFAF92272F347B5", "Windows' authenticatorGetAssertion parses, allow list included");
Check(Ctap.ParseGetAssertion(Convert.FromHexString("A3016B776562617574686E2E696F025820E72908CE942EDFAB444DA9A1AECEE8DC72852972A7B57A7D05CBF29EAD50E4F005A2627570F5627576F5")).Allow.Count == 0, "and without one (a discoverable sign-in)");
var rs256Only = new System.Formats.Cbor.CborWriter();
rs256Only.WriteStartMap(4);
rs256Only.WriteInt32(1); rs256Only.WriteByteString(new byte[32]);
rs256Only.WriteInt32(2); rs256Only.WriteStartMap(1); rs256Only.WriteTextString("id"); rs256Only.WriteTextString("example.com"); rs256Only.WriteEndMap();
rs256Only.WriteInt32(3); rs256Only.WriteStartMap(1); rs256Only.WriteTextString("id"); rs256Only.WriteByteString([1]); rs256Only.WriteEndMap();
rs256Only.WriteInt32(4); rs256Only.WriteStartArray(1); rs256Only.WriteStartMap(2); rs256Only.WriteTextString("alg"); rs256Only.WriteInt32(-257); rs256Only.WriteTextString("type"); rs256Only.WriteTextString("public-key"); rs256Only.WriteEndMap(); rs256Only.WriteEndArray();
rs256Only.WriteEndMap();
Check(!Ctap.ParseMakeCredential(rs256Only.Encode()).Es256, "a site that takes only RS256 isn't offered ES256");
try { Ctap.ParseGetAssertion([0xa0]); Check(false, "a request without its rpId is refused"); }
catch (System.Formats.Cbor.CborContentException) { Check(true, "a request without its rpId is refused"); }
Check(Convert.ToHexString(Ctap.Info(Guid.Empty)) == "A50182684649444F5F325F30684649444F5F325F3103500000000000000000000000000000000004A362726BF5627570F5627576F5098168696E7465726E616C0A81A263616C672664747970656A7075626C69632D6B6579",
    "authenticatorGetInfo, as Windows took it");

// Replies from real passkeys, checked as a site would.
var made = await m.Call(c => c.PasskeyRegister(null, "webauthn.io", "WebAuthn.io", "alice", "uh-1"u8.ToArray()));
var mcReply = new System.Formats.Cbor.CborReader(Ctap.MakeCredentialReply(made.AttestationObject), System.Formats.Cbor.CborConformanceMode.Ctap2Canonical);
mcReply.ReadStartMap();
Check(mcReply.ReadInt32() == 1 && mcReply.ReadTextString() == "none" && mcReply.ReadInt32() == 2, "the makeCredential reply is {1: \"none\", 2: authData, 3: {}} in CTAP2 canonical form");
var authData = mcReply.ReadByteString();
Check(mcReply.ReadInt32() == 3 && mcReply.ReadStartMap() == 0, "with an empty attStmt");
var credId = authData[55..(55 + made.CredentialId.Length)];
Check(credId.SequenceEqual(made.CredentialId) && authData[..32].SequenceEqual(SHA256.HashData("webauthn.io"u8)), "its authData holds the new credential for the site");
var cose = authData[(55 + credId.Length)..];
using var site = ECDsa.Create(new ECParameters { Curve = ECCurve.NamedCurves.nistP256, Q = new ECPoint { X = cose[10..42], Y = cose[45..77] } });
var pk = m.Core.PasskeysFor("webauthn.io").Single(p => p.CredentialId.SequenceEqual(made.CredentialId));
var cdh = SHA256.HashData("{\"type\":\"webauthn.get\"}"u8);
var signed = await m.Call(c => c.PasskeyAssert(pk.AccountId, pk.VaultId, pk.ItemId, "webauthn.io", pk.CredentialId, cdh));
var gaReply = new System.Formats.Cbor.CborReader(Ctap.GetAssertionReply(pk.CredentialId, signed.AuthenticatorData, signed.Signature, signed.UserHandle, pk.UserName), System.Formats.Cbor.CborConformanceMode.Ctap2Canonical);
gaReply.ReadStartMap();
gaReply.ReadInt32(); gaReply.ReadStartMap(); gaReply.ReadTextString(); var replyId = gaReply.ReadByteString(); gaReply.ReadTextString(); var type = gaReply.ReadTextString(); gaReply.ReadEndMap();
gaReply.ReadInt32(); var replyAd = gaReply.ReadByteString();
gaReply.ReadInt32(); var sig = gaReply.ReadByteString();
gaReply.ReadInt32(); gaReply.ReadStartMap(); gaReply.ReadTextString(); var handle = gaReply.ReadByteString(); gaReply.ReadTextString(); var name = gaReply.ReadTextString(); gaReply.ReadEndMap();
gaReply.ReadEndMap();
Check(replyId.SequenceEqual(made.CredentialId) && type == "public-key" && Encoding.UTF8.GetString(handle) == "uh-1" && name == "alice", "the getAssertion reply names the credential and the user");
Check(site.VerifyData((byte[])[.. replyAd, .. cdh], sig, HashAlgorithmName.SHA256, DSASignatureFormat.Rfc3279DerSequence), "and its signature verifies with the key the site saved");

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
var wrapped = s2.Raw("session." + m.Known[0].Id)!;
Check(wrapped.StartsWith("dpapi:"), "and it's sealed with DPAPI on top, which no quantum computer opens without this Windows user");
// As 0.1.5 stored it: the AES-GCM seal alone (FakeProtector reverses the bytes).
s2.SetRaw("session." + m.Known[0].Id, Convert.ToBase64String([.. Convert.FromBase64String(wrapped["dpapi:".Length..]).Reverse()]));
Check(s2.Session(m.Known[0].Id, key)!.AccountKey.SequenceEqual(u.AccountKey), "a session stored before that still opens");
var s2b = new Store(dir, new FakeProtector());
Check(s2b.Raw("session." + m.Known[0].Id)!.StartsWith("dpapi:") && s2b.Session(m.Known[0].Id, key)!.AccountKey.SequenceEqual(u.AccountKey), "and the next start wraps it with DPAPI, no Windows Hello needed");
s2.SetRaw("session." + m.Known[0].Id, "dpapi:" + Convert.ToBase64String(new byte[40]));
try { new Store(dir, new RefusingProtector()).Session(m.Known[0].Id, key); Check(false, "one DPAPI won't open counts as damaged, not as a reset Windows Hello"); }
catch (FormatException) { Check(true, "one DPAPI won't open counts as damaged, not as a reset Windows Hello"); }
s2.SaveSession(m.Known[0].Id, u, key);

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

// ----- Sharing, the Inbox and agents -----
var invite = await m.Call(c => c.Invite(acct));
var mb = new Model(Path.Combine(dir, "bob"), "bob's PC", new FakeProtector(), new FakeHello(), new FakeClipboard());
var bs = await mb.AddAccount(c => c.Signup(server, "bob", "a long password for bob", invite), r => (r.Account, r.SecretKey, r.Unlock));
Check(await mb.Added(bs.Account, bs.Unlock, bs.SecretKey, useHello: false), "bob signs up with alex's invite");
var bob = bs.Account.Id;
var bobCode = await mb.Call(c => c.MyVerifyCode(bob));
await m.Call(c => c.Sync(acct)); // picks up the invite's proof
Check(m.Shareable(acct).Any(v => v.IsDefault) && m.Shareable(acct).All(v => !v.IsAccount), "the vault made at signup can be shared, never the Account vault");
var family = await m.Call(c => c.CreateVault(acct, "Family"));
m.Reload();
Check(m.Shareable(acct).Any(v => v.Id == family), "a new vault can");
await m.Call(c => c.ShareVault(acct, family, "bob", Role.Writer, Model.ExpiresAt(86_400)));
var members = await m.Call(c => c.Members(acct, family));
Check(members.Any(x => x.Username == "bob" && x.Role == Role.Writer && x.Verified && x.Expires > 0) && members.Any(x => x.IsMe),
    "shared with bob, until tomorrow, and verified through the invite");
await m.Call(c => c.SendItem(acct, vault, id, "bob", null));
mb.SyncAll();
await Until(() => !mb.Syncing && mb.InboxCount == 1, "an item sent to bob is in his Inbox after a sync");
var entry = mb.Inbox(bob)[0];
Check(entry.From == "alex" && entry.Verified && !Model.FromMyAgent(entry) && entry.Content is InboxContent.Item { ItemValue.Title: "GitHub" }, "from alex, verified");
Check(mb.Writable(bob).Any(v => v.Id == family), "bob can save it to the shared vault");
await mb.Call(c => c.SaveFromInbox(bob, entry.Id, family));
mb.DropInbox(bob, entry.Id);
Check(mb.InboxCount == 0, "saved, it leaves the Inbox at once");
mb.SyncAll();
await Until(() => !mb.Syncing && mb.Core.Items(bob, family, "GitHub", false).Length == 1 && mb.InboxCount == 0, "and is in the vault, not back in the Inbox");
await m.Call(c => c.SendItem(acct, vault, id, "bob", Model.ExpiresAt(3_600)));
mb.SyncAll();
await Until(() => !mb.Syncing && mb.InboxCount == 1, "another one");
await mb.Call(c => c.DismissMessage(bob, mb.Inbox(bob)[0].Id));
mb.DropInbox(bob, mb.Inbox(bob)[0].Id);
mb.SyncAll();
await Until(() => !mb.Syncing && mb.InboxCount == 0, "dismissed, it's gone");
await m.Call(c => c.SendItem(acct, vault, id, "bob", null));
mb.SyncAll();
await Until(() => !mb.Syncing && mb.InboxCount == 1, "and a third");
mb.Lock();
Check(mb.InboxCount == 0 && mb.Inbox(bob).Length == 0, "a lock empties the Inbox");
Check(Text.TaskbarBadge(0) == null && Text.TaskbarBadge(1) == ("1", "Inbox, 1") && Text.TaskbarBadge(9)?.Label == "9" && Text.TaskbarBadge(12) == ("9+", "Inbox, 12"), "the taskbar badge: none at 0, the count up to 9, then 9+");
mb.Flash("Saved Netflix");
Check(mb.Toast == null, "work that ends after a lock shows no toast over the lock screen");
Check(await m.Call(c => c.VerifyScanned(acct, bobCode)) == "bob", "scanning bob's code verifies him");
await m.Call(c => c.Revoke(acct, family, "bob"));
Check((await m.Call(c => c.Members(acct, family))).All(x => x.Username != "bob"), "removing bob takes him off the vault");
var newAgent = await m.Call(c => c.CreateAgent(acct, "deploy-bot", family, Role.Reader, Model.ExpiresAt(604_800)));
Check(newAgent.Key.StartsWith("ptk_") && newAgent.Warning == null, "a new agent's key, shown once");
var agents = await m.Call(c => c.Agents(acct));
Check(agents.Length == 1 && agents[0].Name == "deploy-bot" && !agents[0].Disabled && agents[0].Access[0].VaultId == family && agents[0].Access[0].Role == Role.Reader,
    "the agent can view the vault it was given");
await m.Call(c => c.DisableUser(acct, "deploy-bot"));
Check((await m.Call(c => c.Agents(acct)))[0].Disabled, "turned off, its key stops working");
Check(Text.RoleName(Role.Owner) == "Can manage" && Text.RoleName(null) == "Access ended", "roles as the apps word them");

// ----- Teams: Remove against the server, then its steps against stand-ins -----
Check(await m.Call(c => c.Team(acct)) is { Team: null, Invites.Length: 0 }, "a server with teams offers Make a team");
await m.Call(c => c.CreateTeam(acct, "Fam", 2));
Check((await m.Call(c => c.Team(acct)))?.Team is { IsOwner: true, Name: "Fam", Asked: 2, Until: null }, "a new team, not paid for yet");
var teamVault = await m.Call(c => c.CreateVault(acct, "Team"));
await m.Call(c => c.ShareVault(acct, teamVault, "bob", Role.Reader, null));
m.Reload();
var bobVaults = await m.Call(c => c.TeamVaults(acct, "bob"));
Check(bobVaults.SequenceEqual([teamVault]), "the vaults alex owns that list bob");
var outOfTeam = new TeamRemoval("bob", [.. bobVaults.Select(v => (v, Text.VaultName(m.Vault(acct, v)!)))], () => m.Call(c => c.RemoveTeamMember(acct, "bob")), v => m.Call(c => c.Revoke(acct, v, "bob")));
Check(await outOfTeam.Run(alsoVaults: true) == "bob is out of your team and its vaults." && outOfTeam.Removed, "the server's \"they aren't in the team\" counts as out already");
Check((await m.Call(c => c.TeamVaults(acct, "bob"))).Length == 0, "and he's out of the vault");
await m.Call(c => c.DeleteTeam(acct));
var teamCalls = new List<string>();
var failVault = "v2";
var removal = new TeamRemoval("carol", [("v1", "Family"), ("v2", "Work"), ("v3", "Trip")],
    () => { teamCalls.Add("remove"); throw new PlaintextException.Server("they aren't in the team"); },
    v => { teamCalls.Add(v); if (v == failVault) throw new PlaintextException.Network("Couldn't reach the server."); return Task.CompletedTask; });
try { await removal.Run(alsoVaults: true); Check(false, "a vault that fails stops Remove"); }
catch (UserError e) { Check(e.Message == "carol is out of your team, but still in Work, Trip: Couldn't reach the server.", "a vault that fails names the ones left"); }
Check(removal.Removed && teamCalls.SequenceEqual(["remove", "v1", "v2"]), "someone already out of the team counts as removed, and the vaults go one at a time");
failVault = "";
Check(await removal.Run(alsoVaults: true) == "carol is out of your team and its vaults." && teamCalls.SequenceEqual(["remove", "v1", "v2", "v2", "v3"]), "trying again carries on, without removing them twice");
var refused = new TeamRemoval("dave", [("v1", "Family")], () => throw new PlaintextException.Server("only the team's owner can do that"), _ => Task.CompletedTask);
try { await refused.Run(alsoVaults: true); Check(false, "any other refusal stops Remove"); }
catch (PlaintextException.Server) { Check(!refused.Removed && refused.Vaults.Count == 1, "any other refusal stops Remove"); }
Check(await new TeamRemoval("erin", [("v1", "Family")], () => Task.CompletedTask, _ => throw new InvalidOperationException()).Run(alsoVaults: false) == "erin is out of your team.", "leaving the vaults alone touches none");
var fam = new TeamInfo("id", "Fam", "bob", true, 3, 4, 1798545600, true, true, [], [], null, null);
Check(Text.Paid(fam) == "paid until Dec 29, 2026" && Text.Paid(fam with { Paid = false }) == "its payment ran out on Dec 29, 2026" && Text.Paid(fam with { Until = null }) == "not paid for yet"
    && Text.Seats(fam) == "3 seats paid for (4 asked for)" && Text.Seats(fam with { Seats = 1, Asked = 1 }) == "1 seat paid for" && Text.DayOr(ulong.MaxValue) == "a day this PC can't show", "a team's seats and how long it's paid");
Check(Text.TeamMember(new TeamMemberInfo("carol", 1798545600, null, false, false, false)) == "Joined Dec 29, 2026 · never signed in · No seat"
    && Text.TeamMember(new TeamMemberInfo("bob", 1798545600, 1798545600, true, true, true)) == "You, the owner", "a member's line");

// ----- Security keys for signing in, and deleting the account -----
var kimInvite = await m.Call(c => c.Invite(acct));
var hello4 = new FakeHello();
var m4 = new Model(Path.Combine(dir, "fourth"), "test PC 4", new FakeProtector(), hello4, new FakeClipboard()) { HelloAvailable = true };
const string kimPassword = "a long password for kim";
var kim = await m4.AddAccount(c => c.Signup(server, "kim", kimPassword, kimInvite), r => (r.Account, r.SecretKey, r.Unlock));
Check(await m4.Added(kim.Account, kim.Unlock, kim.SecretKey, useHello: false), "kim signs up on a fourth PC");
var kimId = kim.Account.Id;
var yubikey = new SoftKey();
try { await m4.AddSigninKey(kimId, "wrong", "YubiKey", yubikey, []); Check(false, "adding a key needs the right password"); }
catch (PlaintextException.WrongPassword) { Check((await m4.Call(c => c.SigninKeys(kimId))).Keys.Length == 0, "adding a key needs the right password"); }
var codes = await m4.AddSigninKey(kimId, kimPassword, " YubiKey ", yubikey, []);
var keys = await m4.Call(c => c.SigninKeys(kimId));
Check(codes.Length == 10 && keys.Keys.Single().Name == "YubiKey" && keys.CodesLeft == 10 && !keys.DirectOnly, "the first key comes with recovery codes");
Check(yubikey.Excluded == 0 && yubikey.Proved == 2, "each try asks the key to make the credential, then to prove it");
Check(m4.UnseenCodes(kimId)?.SequenceEqual(codes) == true, "the codes are kept until they're seen");
m4.Lock();
await m4.Unlock(m4.Known[0], kimPassword);
Check(!m4.Locked && m4.Banner?.Contains("recovery codes") == true && m4.UnseenCodes(kimId) != null, "a lock while they show keeps them, and the unlock says where they are");
m4.DismissBanner();
m4.CodesSeen(kimId);
m4.Lock();
await m4.Unlock(m4.Known[0], kimPassword);
Check(m4.UnseenCodes(kimId) == null && m4.Banner?.Contains("recovery codes") != true, "once seen, they're gone, and the unlock says nothing");
var kimTablet = new PlaintextApp(Directory.CreateDirectory(Path.Combine(dir, "kim-tablet")).FullName, "kim's tablet");
try { kimTablet.Login(server, kim.SecretKey, kimPassword); Check(false, "another device now needs the key"); }
catch (PlaintextException.KeyNeeded) { Check(!kimTablet.PendingDirectOnly(), "another device now needs the key, and may use the approval page"); kimTablet.CancelLogin(); }
try { await m4.NewRecoveryCodes(kimId, "wrong"); Check(false, "new recovery codes need the right password"); }
catch (PlaintextException.WrongPassword) { Check(m4.UnseenCodes(kimId) == null, "new recovery codes need the right password"); }
var newCodes = await m4.NewRecoveryCodes(kimId, kimPassword);
Check(newCodes.Length == 10 && !newCodes.Intersect(codes).Any() && m4.UnseenCodes(kimId)?.SequenceEqual(newCodes) == true && (await m4.Call(c => c.SigninKeys(kimId))).CodesLeft == 10,
    "new recovery codes replace the old ones, and are kept until they're seen");
m4.CodesSeen(kimId);
try { await m4.SetSigninDirectOnly(kimId, "wrong", true); Check(false, "direct-only needs the right password"); }
catch (PlaintextException.WrongPassword) { Check(!(await m4.Call(c => c.SigninKeys(kimId))).DirectOnly, "direct-only needs the right password"); }
m4.HelloChanged(true);
await Until(() => !m4.Running.Contains(Model.HelloWork) && m4.Store.HelloSessionId(kimId) != null, "Windows Hello on for kim");
// A password unlock opens another session, so Windows Hello's isn't the one the switch is turned with (a lock forgets the Hello key: a reseal would prompt).
m4.Lock();
await m4.Unlock(m4.Known[0], kimPassword);
var (helloSession, helloPrompts) = (m4.Store.HelloSessionId(kimId), hello4.Prompts);
Check(helloSession != null && helloSession != Ffi.SessionId((await m4.Call(c => c.UnlockData(kimId))).Token), "Windows Hello keeps its own session after a password unlock");
await m4.SetSigninDirectOnly(kimId, kimPassword, true);
Check((await m4.Call(c => c.SigninKeys(kimId))).DirectOnly, "direct-only turns on, and this PC's session (the key let it in) stays");
Check(m4.Store.HelloSessionId(kimId) == helloSession && hello4.Prompts == helloPrompts, "Windows Hello's session, which the key let in, stays sealed without a prompt");
m4.HelloChanged(false);
await Until(() => !m4.Running.Contains(Model.HelloWork) && !m4.Store.AnySession(), "Windows Hello off again");
// A new PC's sign-in, as Onboarding drives it: only a new recovery code finishes it.
var m5 = new Model(Path.Combine(dir, "fifth"), "test PC 5", new FakeProtector(), new FakeHello(), new FakeClipboard());
try { await m5.AddAccount(c => c.Login(server, kim.SecretKey, kimPassword), r => (r.Account, kim.SecretKey, r.Unlock)); Check(false, "a direct-only sign-in needs the key"); }
catch (PlaintextException.KeyNeeded) { Check(m5.Core.PendingDirectOnly() && m5.Core.PendingKeyPage() != null, "a direct-only sign-in says the page won't do"); }
try { await m5.AddAccount(c => c.FinishLogin(null), r => (r.Account, kim.SecretKey, r.Unlock)); Check(false, "without a code it doesn't finish"); }
catch (PlaintextException x) { Check(m5.Core.PendingDirectOnly() && x.Message.Contains("doesn't take approvals on the page"), "without a code it doesn't finish, and still waits"); }
try { await m5.AddAccount(c => c.FinishLogin(codes[0]), r => (r.Account, kim.SecretKey, r.Unlock)); Check(false, "an old recovery code doesn't finish it"); }
catch (PlaintextException.Invalid x) { Check(m5.Core.PendingDirectOnly() && x.Message.Contains("wrong or already used"), "an old recovery code doesn't finish it"); }
var kimFifth = await m5.AddAccount(c => c.FinishLogin(newCodes[0]), r => (r.Account, kim.SecretKey, r.Unlock));
Check(kimFifth.Account.Id == kimId && !m5.Core.PendingDirectOnly() && (await m4.Call(c => c.SigninKeys(kimId))).CodesLeft == 9, "a new recovery code signs in");
Check(await m5.Added(kimFifth.Account, kimFifth.Unlock, kim.SecretKey, useHello: false), "and the fifth PC keeps the account");
// A sixth PC asks the key itself, as KeyStep does: direct-only takes that. A refused answer leaves the sign-in waiting.
var m6 = new Model(Path.Combine(dir, "sixth"), "test PC 6", new FakeProtector(), new FakeHello(), new FakeClipboard());
try { await m6.AddAccount(c => c.Login(server, kim.SecretKey, kimPassword), r => (r.Account, kim.SecretKey, r.Unlock)); Check(false, "the sixth PC needs the key"); }
catch (PlaintextException.KeyNeeded) { Check(m6.Core.PendingKeyRequest().DirectOnly, "the sixth PC needs the key, and the page won't do"); }
try { await m6.AskKey(new SoftKey()); Check(false, "a key the account doesn't have can't answer"); }
catch (UserError) { Check(m6.Core.PendingKeyPage() != null, "a key the account doesn't have can't answer, and the sign-in still waits"); }
yubikey.Rewound = true;
var copied = await m6.AskKey(yubikey);
try { await m6.AddAccount(copied, r => (r.Account, kim.SecretKey, r.Unlock)); Check(false, "an answer whose counter went back is refused"); }
catch (PlaintextException.Invalid x) { Check(x.Message.Contains("counter went backwards") && m6.Core.PendingKeyPage() != null, "an answer whose counter went back is refused, and the sign-in still waits"); }
var kimSixth = await m6.AddAccount(await m6.AskKey(yubikey), r => (r.Account, kim.SecretKey, r.Unlock));
Check(kimSixth.Account.Id == kimId && m6.Core.PendingKeyPage() == null && yubikey.SignedIn == 2, "the key's own answer signs in");
Check(await m6.Added(kimSixth.Account, kimSixth.Unlock, kim.SecretKey, useHello: false), "and the sixth PC keeps the account");
m6.Lock();
await m6.Unlock(m6.Known[0], kimPassword);
Check(!m6.Locked, "and is trusted: its next unlock doesn't ask for the key");
await m4.SetSigninDirectOnly(kimId, kimPassword, false);
Check(!(await m4.Call(c => c.SigninKeys(kimId))).DirectOnly, "direct-only turns off");
try { kimTablet.Login(server, kim.SecretKey, kimPassword); Check(false, "and the page works again"); }
catch (PlaintextException.KeyNeeded) { Check(!kimTablet.PendingDirectOnly(), "and the page works again"); kimTablet.CancelLogin(); }
var spare = new SoftKey();
Check((await m4.AddSigninKey(kimId, kimPassword, "Spare", spare, [.. keys.Keys.Select(k => k.Id)])).Length == 0 && spare.Excluded == 1, "a spare keeps the codes, and the key is told which one it may not be");
var both = (await m4.Call(c => c.SigninKeys(kimId))).Keys;
for (var i = 0; i < both.Length; i++) await m4.RemoveSigninKey(kimId, kimPassword, both[i].Id, last: i == both.Length - 1);
Check((await m4.Call(c => c.SigninKeys(kimId))).Keys.Length == 0, "removing both turns the requirement off");
kimTablet.Login(server, kim.SecretKey, kimPassword);
Check(true, "and the tablet signs in with the password alone");
// A key again, direct-only: the fifth PC's trust went with the last key, so its next unlock asks only for a code.
// Windows Hello sealed before the key, then a password unlock: the key trusts only that session, so turning direct-only
// on ends Windows Hello's, and this one is sealed in its place.
m4.HelloChanged(true);
await Until(() => !m4.Running.Contains(Model.HelloWork) && m4.Store.HelloSessionId(kimId) != null, "Windows Hello on for kim again");
m4.Lock();
await m4.Unlock(m4.Known[0], kimPassword);
var oldHello = m4.Store.HelloSessionId(kimId);
var again = new SoftKey();
var againCodes = await m4.AddSigninKey(kimId, kimPassword, "Again", again, []);
m4.CodesSeen(kimId);
helloPrompts = hello4.Prompts;
await m4.SetSigninDirectOnly(kimId, kimPassword, true);
var current = Ffi.SessionId((await m4.Call(c => c.UnlockData(kimId))).Token);
Check(oldHello != current && m4.Store.HelloSessionId(kimId) == current && hello4.Prompts == helloPrompts + 1, "direct-only ended Windows Hello's session, so this one is sealed in its place");
m4.HelloChanged(false);
await Until(() => !m4.Running.Contains(Model.HelloWork) && !m4.Store.AnySession(), "Windows Hello off once more");
m5.Lock();
try { await m5.Unlock(m5.Known[0], kimPassword); Check(false, "a direct-only unlock needs a code"); }
catch (PlaintextException.KeyNeeded) { Check(m5.KeyDirectOnly && m5.KeyPage != null, "a direct-only unlock says the page won't do"); }
// Back (CancelKeyStep) while the server answers: the account it opened still unlocks, not left open behind "Locked".
var answered = new TaskCompletionSource();
var goOn = new TaskCompletionSource();
var finishing = m5.FinishUnlock(c => { try { var r = c.FinishLogin(againCodes[0]); answered.TrySetResult(); goOn.Task.Wait(); return r; } finally { answered.TrySetResult(); } });
await answered.Task;
m5.CancelKeyStep();
goOn.SetResult();
await finishing;
Check(!m5.Locked && m5.KeyPage == null, "and a recovery code opens it, also when the step was cancelled while the server answered");
await m4.RemoveSigninKey(kimId, kimPassword, (await m4.Call(c => c.SigninKeys(kimId))).Keys.Single().Id, last: true);
try { await m4.DeleteAccount(kimId, "wrong"); Check(false, "deleting the account needs the password"); }
catch (PlaintextException.WrongPassword) { Check(m4.Known.Count == 1 && !m4.Locked, "deleting the account needs the password"); }
await m4.DeleteAccount(kimId, kimPassword);
Check(m4.Known.Count == 0 && m4.Locked && m4.Store.SecretKey(kimId) == null, "deleted, the PC forgets it as a sign-out does");
try { new PlaintextApp(Directory.CreateDirectory(Path.Combine(dir, "kim-later")).FullName, "later").Login(server, kim.SecretKey, kimPassword); Check(false, "and it's gone from the server"); }
catch (PlaintextException) { Check(true, "and it's gone from the server"); }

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

/// <summary>A FIDO2 key in software, as Windows hands one's answers back (P-256, ES256).</summary>
sealed class SoftKey : ISecurityKey
{
    readonly ECDsa key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
    readonly byte[] id = RandomNumberGenerator.GetBytes(16);
    uint count;
    public int Excluded, Proved;

    public Task<byte[]> Register(SigninKeyRequest r, IReadOnlyList<byte[]> exclude)
    {
        Excluded = exclude.Count;
        var p = key.ExportParameters(false).Q;
        var cose = new System.Formats.Cbor.CborWriter(System.Formats.Cbor.CborConformanceMode.Ctap2Canonical);
        cose.WriteStartMap(5);
        cose.WriteInt32(1); cose.WriteInt32(2);
        cose.WriteInt32(3); cose.WriteInt32(-7);
        cose.WriteInt32(-1); cose.WriteInt32(1);
        cose.WriteInt32(-2); cose.WriteByteString(p.X!);
        cose.WriteInt32(-3); cose.WriteByteString(p.Y!);
        cose.WriteEndMap();
        return Task.FromResult<byte[]>([.. SHA256.HashData(Encoding.UTF8.GetBytes(r.RpId)), 0x41, 0, 0, 0, 0, .. new byte[16], 0, (byte)id.Length, .. id, .. cose.Encode()]);
    }

    public Task<(byte[] AuthData, byte[] Signature)> Prove(string rpId, SigninKeyProof p)
    {
        Proved++;
        return Task.FromResult(Sign(rpId, p.ClientData));
    }

    /// <summary>Sign-ins it answered; with <see cref="Rewound"/>, the next answer's counter went back (a copied key).</summary>
    public int SignedIn;
    public bool Rewound;

    public Task<(byte[] Id, byte[] AuthData, byte[] Signature)> SignIn(PendingKeyRequest r)
    {
        if (!r.CredentialIds.Any(c => c.SequenceEqual(id))) throw new UserError("Windows got no answer from the security key.");
        SignedIn++;
        var was = count;
        if (Rewound) { Rewound = false; count = 0; }
        var (ad, sig) = Sign(r.RpId, r.ClientData);
        count = Math.Max(count, was);
        return Task.FromResult((id, ad, sig));
    }

    (byte[], byte[]) Sign(string rpId, byte[] clientData)
    {
        count++;
        byte[] ad = [.. SHA256.HashData(Encoding.UTF8.GetBytes(rpId)), 0x01, (byte)(count >> 24), (byte)(count >> 16), (byte)(count >> 8), (byte)count];
        return (ad, key.SignData([.. ad, .. SHA256.HashData(clientData)], HashAlgorithmName.SHA256, DSASignatureFormat.Rfc3279DerSequence));
    }
}

sealed class FakePrompts : IClientPrompts
{
    public bool Yes = true;
    public List<string> Asked = [];
    public int Shown;
    public Task<bool> Pair(string name, string code) { Asked.Add($"{name}: {code}"); During?.Invoke(); return Task.FromResult(Yes); }
    /// <summary>What happens while the prompt is up.</summary>
    public Action? During;
    public Task<bool> Allow(string message) { Asked.Add(message); During?.Invoke(); return Task.FromResult(Yes); }
    public void ShowUnlock() => Shown++;
    public void KeepShown() { }
}

sealed class FakeClipboard : IClipboard
{
    public string? Text;
    public bool Sensitive;
    public void Copy(string text, bool sensitive) { Text = text; Sensitive = sensitive; }
    public void ClearIfOurs() => Text = null;
}

sealed class RefusingProtector : IProtector
{
    public byte[] Protect(byte[] data) => throw new CryptographicException("Not this user's.");
    public byte[] Unprotect(byte[] data) => throw new CryptographicException("Not this user's.");
}

sealed class FakeProtector : IProtector
{
    public byte[] Protect(byte[] data) => [.. data.Reverse()];
    public byte[] Unprotect(byte[] data) => [.. data.Reverse()];
}
