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
    for (var i = 0; i < 600 && !done(); i++) await Task.Delay(50); // up to 30 s, for a loaded CI runner
    Check(done(), what);
}

// ----- QR codes, any script in them, read back as a camera would -----
string? Seen(string text)
{
    using var code = Qr.Code(text);
    var side = code.ModuleMatrix.Count * 6;
    var px = new byte[side * side * 4];
    for (var i = 0; i < side * side; i++)
    {
        var v = code.ModuleMatrix[i / side / 6][i % side / 6] ? (byte)0 : (byte)255;
        (px[i * 4], px[i * 4 + 1], px[i * 4 + 2], px[i * 4 + 3]) = (v, v, v, 255);
    }
    return Qr.Read(px, side, side);
}
var network = Ffi.ItemTemplate("wifi");
string[] typed = ["Café; 北京 \"5G\"", "p;a:s,s\\w", "WPA2"];
network = network with { Sections = [network.Sections[0] with { Fields = [.. network.Sections[0].Fields.Select((f, i) => f with { Value = typed[i] })] }] };
var wifi = (Ffi.WifiCode(network) as WifiCode.Code)?.Text;
// A newer version finds the older one running with its data folder by the tray windows' titles.
Check(Upgrade.Pick(["Plaintext"], "K1", "0.1.18") == (0, true), "0.1.17 and earlier don't tell their version, so they're older");
Check(Upgrade.Pick(["K2 0.1.18", "Plaintext", "K1 0.1.18"], "K1", "0.1.19") == (2, true) && Upgrade.Pick(["Plaintext", "K2 0.1.17"], "K1", "0.1.18") == (0, true), "another data folder's copy isn't the one");
Check(Upgrade.Pick(["K1 0.1.9"], "K1", "0.1.10") == (0, true) && Upgrade.Pick(["K1 0.1.18"], "K1", "0.1.18") == (0, false) && Upgrade.Pick(["K1 0.2.0"], "K1", "0.1.99") == (0, false) && Upgrade.Pick(["K1 x"], "K1", "0.1.18") == (0, false), "versions compare by number, and only an older one is restarted");
Check(Upgrade.Pick([], "K1", "0.1.18") == (-1, false) && Upgrade.Pick(["K2 0.1.17", "K10 0.1.17"], "K1", "0.1.18") == (-1, false) && Upgrade.Pick(["Plaintext", "Plaintext"], "K1", "0.1.18") == (-1, false), "none when there's no telling");

// The portable zip's own updates: which version is out, and whether Scoop installed this one.
Check(Upgrade.Newer("""{"version": "0.1.10"}""", "0.1.9") == "0.1.10" && Upgrade.Newer("""{"version": "0.1.9"}""", "0.1.9") == null && Upgrade.Newer("""{"version": "0.1.8"}""", "0.1.9") == null, "a newer version, by number");
Check(new[] { "<html>", "{}", """{"version": 2}""", """{"version": "1"}""", """{"version": "0.2.0'; calc"}""" }.All(x => Upgrade.Newer(x, "0.1.9") == null), "and nothing but a version");
var scoopRoot = Path.Combine(dir, "it's scoop");
var scoopApp = Path.Combine(scoopRoot, "apps", "plaintext-desktop", "current");
Directory.CreateDirectory(scoopApp);
Check(Upgrade.ScoopRoot(scoopApp + Path.DirectorySeparatorChar) == null, "with no Scoop beside it, not the person's own");
Directory.CreateDirectory(Path.GetDirectoryName(Upgrade.ScoopScript(scoopRoot))!);
File.WriteAllText(Upgrade.ScoopScript(scoopRoot), "");
File.WriteAllText(Path.Combine(scoopApp, "Plaintext.exe"), "");
File.WriteAllText(Path.Combine(scoopApp, "scoop-install.json"), """{"bucket": "plaintext", "hold": true}""");
Check(Upgrade.ScoopRoot(scoopApp) == null, "nor one the person holds at its version");
File.WriteAllText(Path.Combine(scoopApp, "scoop-install.json"), """{"bucket": "plaintext"}""");
Check(Upgrade.ScoopRoot(scoopApp + Path.DirectorySeparatorChar) == Path.GetFullPath(scoopRoot) && Upgrade.ScoopRoot(scoopRoot) == null && Upgrade.ScoopRoot(Path.GetPathRoot(Path.GetFullPath(dir))!) == null, "Scoop's folder, from the app's");
var version = Path.Combine(scoopRoot, "apps", "plaintext-desktop", "0.1.9", "Plaintext.exe");
Check(Upgrade.Lasting(version) == Path.GetFullPath(Path.Combine(scoopApp, "Plaintext.exe")) && Upgrade.Lasting(Path.Combine(scoopApp, "Plaintext.exe")) == Path.GetFullPath(Path.Combine(scoopApp, "Plaintext.exe")) && Upgrade.Lasting(Path.Combine(dir, "Plaintext.exe")) == Path.Combine(dir, "Plaintext.exe"), "what starts at login outlasts Scoop's updates");
Check(Upgrade.ScoopUpdate(scoopRoot, "0.1.10", 7) is var run && run.Contains("-Id 7 ") && run.Contains("it''s scoop") && !run.Contains("it's scoop"), "a quote in the folder's name stays inside it");
Directory.Delete(scoopRoot, true);
Check(wifi == """WIFI:T:WPA;S:Café\; 北京 \"5G\";P:p\;a\:s\,s\\w;;""" && Seen(wifi) == wifi, "a Wi-Fi item's code reads back whole");

// A generated SSH key goes into its item, which then shows what the key gives; a TextBox's line breaks don't break it.
var sshItem = Ffi.SshFill(Ffi.ItemTemplate("ssh_key"), 0, 0, "", Ffi.SshGenerate(SshKeyKind.Ed25519));
var keyText = sshItem.Sections[0].Fields[0].Value;
Check(sshItem.Sections[0].Fields.Any(f => f.Value.StartsWith("ssh-ed25519 ")) && Ffi.SshShown(sshItem) is { PublicKey: null, FileName: "id_ed25519" } && Ffi.SshFile(sshItem) == keyText
    && Ffi.SshImport(keyText.Replace('\n', '\r'), "") is SshImport.Key, "an SSH key goes into its item");

// ----- Languages (L10n) -----
Check(new ulong[] { 0, 1, 2, 3, 10, 11, 99, 100, 103, 111 }.Select(n => L10n.Plural("ar", n)).SequenceEqual(["zero", "one", "two", "few", "few", "many", "many", "other", "few", "many"])
    && new ulong[] { 1, 2, 5, 11, 12, 21, 22, 25, 111 }.Select(n => L10n.Plural("ru", n)).SequenceEqual(["one", "few", "many", "many", "many", "one", "few", "many", "many"])
    && new ulong[] { 0, 1, 2 }.Select(n => L10n.Plural("fr", n)).SequenceEqual(["one", "one", "other"]) && L10n.Plural("pt-PT", 0) == "other" && L10n.Plural("ja", 1) == "other", "CLDR plural categories");
Check(new[] { "de-AT", "en-US", "zh-TW", "zh-CN", "zh-HK", "zh-Hans-HK", "zh-Hant", "pt", "pt-AO", "pt-BR", "in-ID", "sr-Latn", "nb-NO", "zha" }.Select(L10n.Matched)
    .SequenceEqual(["de", "en", "zh-Hant", "zh-Hans", "zh-Hant", "zh-Hans", "zh-Hant", "pt-BR", "pt-PT", "pt-BR", "id", null, null, null]), "Windows language names");
Check(L10n.Fill("Delete {name}?", [("name", "{n}")]) == "Delete {n}?" && L10n.Fill("{a} and {b} {", [("a", "1")]) == "1 and {b} {", "placeholders fill in one pass");
Check(Lf("{n} items", ("n", 1)) == "1 item" && Lf("{n} items", ("n", 1234)) == "1,234 items", "English plural forms are embedded");
L10n.Init("", ["sr-Latn", "de-DE", "fr-FR"]);
Check(L10n.Language == "de" && L("Cancel") == "Abbrechen" && Lf("{n} items", ("n", 1234)) == "1.234 Einträge" && Lookup("not a key") == "not a key", "the first Windows language Plaintext has, from the embedded strings");
Check(L10n.Lower("Secret Key (PIN)") == "Secret Key (PIN)", "German keeps a label's capitals mid-sentence");
L10n.Init("ar", ["de-DE"]);
Check(L10n.Rtl && L10n.Language == "ar" && Lf("{n} items", ("n", 3)).Contains("\u2068\u200E3\u200E\u2069")
    && L10n.Isolate("Disney+") == "\u2068\u200EDisney+\u200E\u2069" && L10n.Isolate("العائلة") == "\u2068العائلة\u2069" && L10n.Fill("{a}", [("a", "x")]) == "x"
    && L("Cancel").StartsWith('\u200F') && Lookup("alex") == "alex", "a chosen language wins, Arabic reads right to left, its translations start right to left and its values are isolated");
L10n.Init("", []);
Check(L10n.Language == "en" && L("Cancel") == "Cancel" && L10n.Lower("Secret Key (PIN)") == "secret key (PIN)" && L10n.Lower("Copy URL") == "copy URL", "English when Windows has none Plaintext speaks, and labels lowercased mid-sentence");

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
// ----- Dates in the regional format, and fields' names -----
foreach (var (region, day, month) in new[] { ("en-GB", "05/12/2027", "12/2027"), ("en-US", "12/05/2027", "12/2027"), ("de-DE", "05.12.2027", "12.2027"), ("sv-SE", "2027-12-05", "2027-12"), ("th-TH", "05/12/2027", "12/2027"), ("ar-SA", "05/12/2027", "12/2027"), ("ja-JP", "2027/12/05", "2027/12") })
{
    System.Globalization.CultureInfo.CurrentCulture = new System.Globalization.CultureInfo(region);
    var (d1, m1) = (new FieldData("Expiry date", "date", "2027-12-05", ""), new FieldData("Expiry date", "month_year", "2027-12", ""));
    Check(Text.FieldValue(d1) == day && Text.FieldValue(m1) == month && Ffi.DateTyped("date", day, Text.DateSample) == d1.Value && Ffi.DateTyped("month_year", month, Text.DateSample) == m1.Value, $"dates as {region} writes them ({Text.DateSample})");
    Check(Text.FieldValue(d1 with { Value = "04/05/2027" }) == "04/05/2027" && Text.FieldValue(d1 with { Kind = "text" }) == "2027-12-05", $"and what isn't one as it is ({region})");
}
System.Globalization.CultureInfo.CurrentCulture = culture;
foreach (var language in new[] { "de", "ar" })
{
    L10n.Init(language, []);
    Check(Text.FieldNameTyped("Expiry date") != "Expiry date" && !Text.FieldNameTyped("Expiry date").StartsWith('\u200F'), $"a built-in field's name in {language}");
    Check(Text.FieldNameKept("Expiry date", Text.FieldNameTyped("Expiry date")) == "Expiry date" && Text.FieldNameKept("Text", " Sort code ") == "Sort code", "left as it's shown it stays in English, and one typed is kept as typed");
}
L10n.Init("", []);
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
await m.Pushing;
Check(m.Core.Accounts().All(a => !a.Pending) && m.Banner == null, "Save keeps it here at once and sends it in the background");
Check(m.Items.First(i => i.Id == id).Brand == "github" && Ffi.BrandTile("github", false) is { Path: ['M', ..], W: > 0 }, "with GitHub's built-in logo (the ffi is built with its brands)");
// The sidebar's folds (UI.md "Desktop sidebar"): open at first, by account and "tags", kept on this PC.
Check(m.Store.Folded.Count == 0, "the accounts and Tags are open at first");
m.Store.Fold(acct, true);
m.Store.Fold("tags", true);
m.Store.Fold("tags", true);
m.Store.Fold("other", true);
Check(new Store(dir, new FakeProtector()).Folded.SequenceEqual([acct, "tags", "other"]), "what's folded is kept, once each");
m.Store.Forget("other");
m.Store.Fold(acct, false);
Check(new Store(dir, new FakeProtector()).Folded.SequenceEqual(["tags"]), "an account opened again, or signed out of, isn't kept");
m.Store.Fold("tags", false);

Check(m.Store.SiteIcons && m.Core.SiteIcon(acct, "github.com") == null, "website icons are on by default, and none is kept yet");
m.SetSiteIcons(false);
Check(!new Store(dir, new FakeProtector()).SiteIcons && m.Core.FetchSiteIcon(acct, "github.com") == null, "turned off, it's saved and no site is asked");
m.SetSiteIcons(true);
m.SetQuery("git");
Check(m.Items.Length == 1 && m.Items[0].Title == "GitHub", "search finds it");
m.SetQuery("");
m.CopyField(gh, "password");
Check(clip.Text == data.Password && clip.Sensitive, "copying the password marks it sensitive");
m.Store.ClipboardSeconds = 1;
m.CopyField(gh, "username");
Check(clip.Text == data.Username && !clip.Sensitive, "a username isn't sensitive");
m.CopyField(Ffi.ItemTemplate("login") with { Totp = "JBSWY3DPEHPK3PXP" }, "totp");
Check(clip.Text is { Length: 6 } && clip.Sensitive, "copying a one-time code copies the code");
clip.Text = null;
m.CopyField(Ffi.ItemTemplate("login") with { Totp = "not a code!" }, "totp");
Check(clip.Text == null && m.Toast?.Message == "That one-time code setting isn’t valid.", "a code that can't be worked out says so");
m.Copy("secret", "Password");
await Until(() => clip.Text == null, "a copied secret is cleared after the set time");
Check(m.Toast?.Message == "Password copied", "a copy says so");
var away = 0;
m.ValueCopied += () => away++;
m.CopyField(gh, "password");
Check(away == 0 && !m.Store.MinimizeAfterCopy, "Minimize after copying is off by default");
m.Store.MinimizeAfterCopy = true;
m.CopyField(gh, "password");
m.CopyValue("a field", "Field", sensitive: false);
Check(away == 2, "on, copying an item's value says the window may go");
m.CopyField(gh, "password", quick: true);
m.Copy("a link", "Link");
Check(away == 2, "but not a copy from Quick Access or of anything else");
m.Store.MinimizeAfterCopy = false;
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

// ----- The sidebar's kinds and tags, and the tag menu (UI.md "Desktop sidebar") -----
await m.Save(acct, vault, id, id, m.Item(gh)! with { Tags = ["work", "Code"] });
var noteId = Ffi.NewItemId();
await m.Save(acct, vault, null, noteId, Ffi.ItemTemplate("note") with { Title = "Wi-Fi at work", Tags = ["work"] });
Check(m.Kinds.Select(k => k.Kind).SequenceEqual(m.Kinds.Select(k => k.Kind).OrderBy(k => Ffi.ItemKinds().ToList().FindIndex(x => x.Id == k))) && m.Kinds.Contains(("note", 1, "")) && m.Kinds.Any(k => k.Kind == "login" && k.Count >= 2), "kinds in New item's order, each with its count");
Check(m.Tags.SequenceEqual([("Code", 1), ("work", 2)]), "tags A to Z whatever their case, each with its count");
m.SetFilter(new Filter.Kind("note"));
Check(m.Items.Select(i => i.Id).SequenceEqual([noteId]), "a kind's list");
m.SetQuery("wi-fi");
Check(m.Items.Length == 1 && m.Tags.Length == 2, "a search narrows it without reading the sidebar again");
m.SetQuery("");
m.SetFilter(new Filter.Tag("work"));
Check(m.Items.Length == 2, "a tag's list");
Check(m.Core.SuggestTags("").SequenceEqual(["work", "Code"]) && m.Core.SuggestTags("Code, WO").SequenceEqual(["work"]) && Ffi.PickTag("Code, WO", "work") == "Code, work, ", "the tags in use are offered as one is typed, and the one picked takes its place");
m.Retag("work", " job ");
await Until(() => !m.Running.Contains("retag") && m.Tags.SequenceEqual([("Code", 1), ("job", 2)]), "renaming a tag renames it on every item");
Check(m.Filter is Filter.Tag { Name: "job" } && m.Items.Length == 2 && m.Toast?.Message == "Renamed the tag on 2 items", "the list follows it to its new name, and a toast says how many changed");
m.Retag("job", "Code");
await Until(() => !m.Running.Contains("retag") && m.Tags.SequenceEqual([("Code", 2)]), "renaming onto a tag an item has already makes the two one");
m.SetFilter(new Filter.Kind("note"));
m.Retag("Code", null);
await Until(() => !m.Running.Contains("retag") && m.Tags.Length == 0 && m.Toast?.Message == "Took the tag off 2 items", "removing a tag takes it off every item");
Check(m.Filter is Filter.Kind, "a list not showing the tag stays");
m.Delete(new ItemRef(acct, vault, noteId), "Wi-Fi at work");
await Until(() => m.Filter is Filter.All && !m.Kinds.Any(k => k.Kind == "note"), "the last item of a kind gone, the list goes back to all items");
Check(Model.ListWidth(0, 1000, 300, 420) == 300 && Model.ListWidth(0, 1400, 300, 420) == 350 && Model.ListWidth(0, 2400, 300, 420) == 420, "a list never dragged takes a quarter of the panes, 300 to 420");
Check(Model.ListWidth(700, 1400, 300, 420) == 700 && Model.ListWidth(1200, 1400, 300, 420) == 1400 - Model.ItemMin && Model.ListWidth(100, 1400, 300, 420) == 300 && Model.ListWidth(700, 620, 300, 420) == 300, "a dragged width is kept, within the window and the item's 360");
ItemRef? PickRef(string i) => new(acct, vault, i);
ItemRef?[] pickRows = [null, PickRef("a"), PickRef("b"), null, PickRef("c")];
Check(Model.Pick(pickRows, PickRef("c"), "x/y/b", top: false, beside: true) == 4 && Model.Pick(pickRows, PickRef("gone"), $"{acct}/{vault}/b", false, true) == 2
    && Model.Pick(pickRows, null, "", false, true) == 1 && Model.Pick(pickRows, PickRef("c"), "", top: true, beside: true) == 1, "one item stays selected: the one before, the last one opened, else the first; the top match as the search changes");
// ----- Your own item templates (UI.md "Add / edit") -----
var pass = new TemplateData(Ffi.NewItemId(), "Boarding pass", "", "plane", [new SectionData("Flight", [new FieldData("Gate", "text", "", ""), new FieldData("PIN", "concealed", "", "")])]);
await m.KeepTemplate(acct, vault, pass.Id, pass);
Check(m.Templates is [{ CanEdit: true, Template: { Name: "Boarding pass", Icon: "plane" } }], "a template made here is offered");
string? refusedName = null;
try { await m.KeepTemplate(acct, vault, Ffi.NewItemId(), pass with { Name = "login" }); } catch (Exception x) { refusedName = Text.Error(x); }
Check(refusedName != null && m.Templates.Length == 1, "a built-in kind's name is refused");
var flightId = Ffi.NewItemId();
await m.Save(acct, vault, null, flightId, Ffi.ItemFromTemplate(m.Templates[0].Template) with { Title = "Rome" });
await m.KeepTemplate(acct, vault, pass.Id, null);
var flight = m.Item(new ItemRef(acct, vault, flightId))!;
var card = Ffi.ItemTemplate("card");
SectionData[] Typed(SectionData[] s, string kind, string value) => [.. s.Select(x => x with { Fields = [.. x.Fields.Select(f => f.Kind == kind ? f with { Value = value } : f)] })];
string TypeOf(SectionData[] s) => s[0].Fields.First(f => f.Kind == "card_type").Value;
var visa = Ffi.FillCardType("card", Typed(card.Sections, "card_number", "4242424242424242"));
Check(TypeOf(visa) == "Visa" && TypeOf(Ffi.FillCardType("card", Typed(visa, "card_number", "5555555555554444"))) == "Mastercard"
    && TypeOf(Ffi.FillCardType("card", Typed(Typed(card.Sections, "card_type", "Company"), "card_number", "5555555555554444"))) == "Company"
    && TypeOf(Ffi.ShownSections("card", Typed(card.Sections, "card_number", "378282246310005"))) == "American Express"
    && Ffi.ItemBrand("Daily", [], "card", visa) == "visa" && Text.KindName("card") == L("Payment Card"), "a payment card's network comes from its number, unless somebody said another");
// Nearby: at the place, somewhere else, with location refused, and once the list closed.
var gym = Ffi.ItemTemplate("note") with { Title = "Gym locker", Sections = [new SectionData("", [flight.Sections[0].Fields[0] with { Kind = "location", Label = "Where", Value = "Alexanderplatz 1, Berlin (52.52190, 13.41320)" }])] };
var gymId = Ffi.NewItemId();
await m.Save(acct, vault, null, gymId, gym);
var where = (Fix.Found, (Position?)new Position(52.5230, 13.4140, 20));
m.Locate = () => Task.FromResult(where);
m.SetFilter(new Filter.Nearby());
Check(m.HasPlaces && m.Items is [{ Title: "Gym locker" }] && m.Meters.Values.Single() is > 100 and < 200, "an item saved at a place shows in Nearby there");
where = (Fix.Found, new Position(48.8584, 2.2945, 20));
m.LookNearby();
Check(m.Items.Length == 0 && m.Fix == Fix.Found, "and not elsewhere");
where = (Fix.Denied, null);
m.LookNearby();
Check(m.Items.Length == 0 && m.Fix == Fix.Denied, "Nearby knows when location is refused");
where = (Fix.Found, new Position(52.5230, 13.4140, 20));
m.LookNearby();
m.SetFilter(new Filter.All());
Check(m.Here == null && m.Meters.Count == 0 && m.Items.Any(i => i.Title == "Gym locker"), "leaving Nearby forgets where the PC was");
// An answer that comes after the list closed, or while a page is in its place, is nobody's.
var late = new TaskCompletionSource<(Fix, Position?)>();
m.Locate = () => late.Task;
m.SetFilter(new Filter.Nearby());
m.ShowList(false);
late.SetResult(where);
Check(m.Here == null && m.Items.Length == 0, "a page in the list's place ends Nearby's look");
m.LookNearby();
Check(m.Here == null, "and nothing looks behind it");
m.ShowList(true);
Check(m.Here != null && m.Items is [{ Title: "Gym locker" }], "back on the list, Nearby looks again");
m.SetFilter(new Filter.All());
m.Core.DeleteItem(acct, vault, gymId);
m.Reload();
Check(!m.HasPlaces, "with no locations there's no Nearby");
Check(m.Templates.Length == 0 && flight.Kind == "Boarding pass" && flight.Sections[0].Fields[1].Kind == "concealed" && m.Kinds[^1] == ("Boarding pass", 1, "plane") && Text.KindName(flight.Kind) == "Boarding pass", "deleted, its item stays, of its own kind");
Check(Ffi.TemplateFromItem(flight with { Sections = [new SectionData("", [new FieldData("Gate", "text", "B12", "")])] }).Sections[0].Fields[0].Value == "", "a template from an item has none of its values");
m.Delete(new ItemRef(acct, vault, flightId), "Rome");
await Until(() => !m.Kinds.Any(k => k.Kind == "Boarding pass"), "and is deleted for the counts below");
var anyItem = m.Core.Items(null, null, "", false)[0];
Check(Model.Pick(pickRows, PickRef("c"), "", top: true, beside: false) == null && Model.KindsAndTags([anyItem with { Kind = "zz_new", Icon = "plane" }, anyItem with { Kind = "login", Icon = "home" }], ["login", "note"]).Kinds.SequenceEqual([("login", 1, ""), ("zz_new", 1, "plane")]), "a narrow window's search selects nothing, and a kind this app doesn't know comes last");
Check(Model.Pick(pickRows, PickRef("c"), "", false, beside: false) == 4 && Model.Pick(pickRows, null, $"{acct}/{vault}/b", false, beside: false) == null && Model.Pick([null], null, "", false, true) == null, "a narrow window selects nothing by itself");
Check(Model.SetupSteps(m.Store, 3, false, true) == (true, false) && Model.SetupSteps(m.Store, 3, false, false) == (false, true) && Model.SetupSteps(m.Store, 20, false, true) == (false, true) && Model.SetupSteps(m.Store, 3, true, false) == (false, false), "Getting started: import until 20 items, then the browser until one pairs");
m.Store.BrowserDismissed = true;
Check(Model.SetupSteps(m.Store, 3, false, false) == (false, false), "the browser step's ✕ ends it");
m.Store.BrowserDismissed = false;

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
Check(rows[0]!["brand"]!.GetValue<string>() == "github", "with each row's built-in logo, for the extension to draw");
var fillr = Ask(new { action = "fill", key = acct, vault, id, page = "https://github.com/login", client = chrome })["ok"]!;
Check(fillr["password"]!.GetValue<string>() == m.Item(gh)!.Password, "it fills the page's login");
Check(Err(Ask(new { action = "fill", key = acct, vault, id, page = "https://github.com.evil.example/", client = chrome })) != null, "but not on another site");
Check(Ask(new { action = "item", key = acct, vault, id, client = chrome })["ok"]!["username"]!.GetValue<string>() == data.Username, "and shows the item");
Check(st["newLogin"]!.GetValue<bool>() && st["words"]!.GetValue<bool>(), "it tells the popup it adds logins and makes passphrases");
var words = Ask(new { action = "generate", recipe = new { type = "memorable", words = 5, separator = ".", capitalize = true, number = false }, client = chrome })["ok"]!["password"]!.GetValue<string>().Split('.');
Check(words.Length == 5 && words.All(w => char.IsUpper(w[0])), "the popup's generator makes passphrases through the app");
Check(Ask(new { action = "generate", recipe = new { type = "memorable", words = 50, separator = "<b>" }, client = chrome })["ok"]!["password"]!.GetValue<string>().Split('-').Length == 10, "within the app's own word counts and separators");
var newName = Ask(new { action = "generate", recipe = new { type = "username" }, client = chrome })["ok"]!["password"]!.GetValue<string>();
Check(System.Text.RegularExpressions.Regex.IsMatch(newName, "^[a-z]{6,18}[0-9]{2}$"), "and usernames");
Ask(new { action = "generated", value = newName, username = true, page = "https://forum.example/join", client = chrome });
Ask(new { action = "generated", value = "never-saved-1", username = false, page = "https://forum.example/join", client = chrome });
var generated = m.Core.GeneratedHistory();
Check(generated.Length == 2 && generated[0] is { Value: "never-saved-1", Username: false, Site: "forum.example" } && generated[1].Value == newName, "the app keeps the history of what the popup's generator made");
var meId = Ffi.NewItemId();
var identity = Ffi.ItemTemplate("identity") with { Title = "Me" };
await m.Save(acct, vault, null, meId, identity with { Sections = [.. identity.Sections.Select(s => s with { Fields = [.. s.Fields.Select(f => f.Kind == "email" ? f with { Value = "me@example.org" } : f)] })] });
Check(Ask(new { action = "ownNames", client = chrome })["ok"]!.AsArray().Any(n => n!["value"]!.GetValue<string>() == "me@example.org" && n["title"]!.GetValue<string>() == "Me"), "and offers the Identity items' addresses");
m.Delete(new ItemRef(acct, vault, meId), "Me");
m.Core.ClearGeneratedHistory();
Check(m.Core.GeneratedHistory().Length == 0 && !Directory.EnumerateFiles(dir, "generated.bin", SearchOption.AllDirectories).Any(), "Clear history deletes it from the disk");
var into = Ask(new { action = "vaults", client = chrome })["ok"]!.AsArray();
Check(into.Any(v => v!["key"]!.GetValue<string>() == acct && v["id"]!.GetValue<string>() == vault && v["name"] != null), "the popup's New login lists the vaults it can go to");
var added = Ask(new { action = "addLogin", key = acct, vault, id, title = "Forum", username = "sam", password = "forum-pw", url = "https://forum.example", notes = "hi", exact = false, client = chrome })["ok"]!["id"]!.GetValue<string>();
var forum = m.Item(new ItemRef(acct, vault, added));
Check(added != id && forum is { Kind: "login", Title: "Forum", Username: "sam", Password: "forum-pw", Notes: "hi", ExactHost: false } && forum.Urls.SequenceEqual(["https://forum.example"]), "and adds a login there");
Check(m.Item(gh)!.Title == "GitHub", "under an id the app makes: a browser can't change a login through it");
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
Check(prompts.Aside == 0, "with its window left up");
Clients.Wait = TimeSpan.FromSeconds(30);
var unlocking = clients.Answer(JsonSerializer.SerializeToNode(new { action = "unlock", client = chrome }));
await m.UnlockWithHello();
Check((await unlocking)["ok"] != null && prompts.Aside == 1, "unlocked there, the window steps aside and the browser is unlocked");
m.Lock();
m.Store.StepAside = false;
unlocking = clients.Answer(JsonSerializer.SerializeToNode(new { action = "unlock", client = chrome }));
var stayed = prompts.Kept;
await m.UnlockWithHello();
Check((await unlocking)["ok"] != null && prompts.Aside == 1 && prompts.Kept == stayed + 1, "or stays, with Return to the browser after unlocking off");
m.Store.StepAside = true;
Clients.Wait = TimeSpan.FromSeconds(1);
m.Lock();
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

// ----- The SSH agent: the pipe's side is App/SshPipe.cs; what goes over it, the questions and the settings are here -----
using (var ec = ECDsa.Create(ECCurve.NamedCurves.nistP256))
{
    var template = Ffi.ItemTemplate("ssh_key");
    var sshId = m.Core.PutItem(acct, vault, null, template with { Title = "GitHub", Sections = [.. template.Sections.Select(x => x with { Fields = [.. x.Fields.Select(f => f.Kind == "ssh_key" ? f with { Value = ec.ExportPkcs8PrivateKeyPem() } : f)] })] });
    var sshKey = m.Core.SshKeys().Single();
    Check(sshKey is { Title: "GitHub", Algorithm: "ECDSA P-256", Problem: null } && sshKey.PublicKey.StartsWith("ecdsa-sha2-nistp256 "), "Settings lists the vault's SSH key");
    var ssh = new SshService(m, clients, a => { _ = Task.Run(a); return true; });
    ssh.Apply();
    Check(ssh.Agent == null, "the SSH agent is off until turned on");
    ssh.Turn(true);
    static byte[] Str(byte[] b) => [(byte)(b.Length >> 24), (byte)(b.Length >> 16), (byte)(b.Length >> 8), (byte)b.Length, .. b];
    var blob = Convert.FromBase64String(sshKey.PublicKey.Split(' ')[1]);
    // As ssh signs in: the session, then a request for the user "git".
    byte[] signIn = [.. Str(new byte[32]), 50, .. Str("git"u8.ToArray()), .. Str("ssh-connection"u8.ToArray()), .. Str("publickey"u8.ToArray()), 1, .. Str("ecdsa-sha2-nistp256"u8.ToArray()), .. Str(blob)];
    byte[] sign = [13, .. Str(blob), .. Str(signIn), 0, 0, 0, 0];
    using var one = ssh.Agent!.Client("ssh");
    var ids = one.Answer([11]);
    Check(ids[0] == 12 && ids[4] == 1 && ids.AsSpan().IndexOf(blob) > 0, "a client sees the key");
    var (askedSsh, left) = (prompts.Asked.Count, prompts.Left);
    Check(one.Answer(sign)[0] == 14 && prompts.Asked[^1] == "Let ssh sign in as git with your SSH key “GitHub”?", "it signs once the person allows it, told who for");
    Check(SshService.Question(new SshAsk("", "GitHub", "git", null, false)) == "Sign in as git with your SSH key “GitHub”?", "without the program's name when Windows doesn't say it");
    await Until(() => prompts.Left > left, "and then the window goes back");
    prompts.Yes = false;
    Check(one.Answer(sign).SequenceEqual(new byte[] { 5 }) && prompts.Asked.Count == askedSsh + 2, "a no gets no signature");
    prompts.Yes = true;
    await ssh.Choose(c => c with { Approval = "once" });
    one.Answer(sign);
    Check(one.Answer(sign)[0] == 14 && prompts.Asked.Count == askedSsh + 3, "Once per key asks once");
    m.Store.SetRaw("sshAgent", JsonSerializer.Serialize(ssh.Choices with { Approval = "never" }));
    ssh.Apply();
    Check(one.Answer(sign)[0] == 14 && prompts.Asked.Count == askedSsh + 4, "Never, written to plaintext.json by another program, still asks");
    await ssh.Choose(c => c with { Approval = "never" });
    Check(one.Answer(sign)[0] == 14 && prompts.Asked.Count == askedSsh + 4, "chosen in Settings, it doesn't");
    // What a server asks for through a forwarded connection.
    Check(one.Answer([27, .. Str("session-bind@openssh.com"u8.ToArray()), .. Str(blob), .. Str([1]), .. Str([1]), 1])[0] == 6 && one.Answer(sign)[0] == 14 && prompts.Asked[^1].Contains("through agent forwarding"), "but what a server asks for always does, and says so");
    await ssh.Choose(c => c with { Off = [sshKey.Fingerprint] });
    Check(one.Answer([11]).SequenceEqual(new byte[] { 12, 0, 0, 0, 0 }) && one.Answer(sign)[0] == 5, "a key turned off isn't offered, nor used");
    await ssh.Choose(c => c with { Off = [] });
    m.Lock();
    var shownSsh = prompts.Shown;
    Check(one.Answer([11]).SequenceEqual(new byte[] { 12, 0, 0, 0, 0 }) && prompts.Shown == shownSsh + 1, "locked, it brings up the window to unlock, and lists nothing if nobody does");
    await m.UnlockWithHello();
    ssh.Turn(false);
    Check(ssh.Agent == null && ssh.Choices is { Approval: "", Sig: "" } && one.Answer(sign)[0] == 5, "off, a client still connected gets nothing");
    m.Core.TrashItem(acct, vault, sshId);
    m.Core.PurgeItem(acct, vault, sshId);
}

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

// ----- Selecting many: one batch move, one batch delete with one Undo -----
var many = new List<ItemRef>();
foreach (var t in new[] { "Router", "Mail", "Bank" })
{
    var r = new ItemRef(acct, vault, Ffi.NewItemId());
    await m.Save(acct, vault, null, r.Item, Ffi.ItemTemplate("password") with { Title = t });
    many.Add(r);
}
many.Add(doc); // already in Office: skipped
var moveSteps = new List<MoveStep>();
var moveCounts = new HashSet<int>();
var outcome = await m.MoveMany(many, m.Vault(acct, work.Id)!, (s, n) => { lock (moveSteps) moveSteps.Add(s); moveCounts.Add(n); });
Check(outcome is { Moved: 3, Skipped: 1, Failed.Length: 0, Name: "Office" } && moveCounts.SetEquals(new[] { 3 }), "a batch move moves them all at once and skips the one already there");
Check(moveSteps.FirstOrDefault() is MoveStep.Checking && moveSteps.Any(s => s is MoveStep.Copying) && moveSteps.LastOrDefault() is MoveStep.Removing, "with its progress by step from the core");
Check(!m.Running.Contains(Model.MovingMany) && m.InBatch.Count == 0, "and it's done");
var batched = m.Core.Items(acct, work.Id, "", false).Where(i => i.Title is "Router" or "Mail" or "Bank").Select(i => new ItemRef(acct, work.Id, i.Id)).ToList();
Check(batched.Count == 3 && many.Take(3).All(r => m.Item(r) == null), "they're in the other vault, not their own");
var deletedDone = false;
m.DeleteMany(batched, () => deletedDone = true);
await Until(() => m.Toast?.Message == "Moved 3 items to Recently Deleted" && m.Toast.Undo != null, "a batch delete offers one Undo");
Check(deletedDone && batched.All(r => m.Item(r)?.Trashed > 0), "and they're all in Recently Deleted");
m.Toast!.Undo!();
await Until(() => batched.All(r => m.Item(r)?.Trashed == 0), "Undo brings them all back");

var plain = Path.Combine(dir, "lease.txt");
File.WriteAllText(plain, "signed in March");
m.Attach(doc, plain);
// The toast comes after the reload that shows the file.
await Until(() => m.Item(doc)?.Files.Length == 1 && m.Toast?.Message == "Attached lease.txt", "attaching a file");
var file = m.Item(doc)!.Files[0];
Check(file.Name == "lease.txt", "named after it");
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
for (var i = 0; i < 6000 && m.Running.Contains("attach/" + doc.Key); i++) await Task.Delay(100); // sealing 64 MB in a debug build takes a while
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
Check(m.Store.Imported && Model.SetupSteps(m.Store, 3, false, true) == (false, true), "an import ends Getting started's import step");
m.Import(acct, ImportFormat.Bitwarden, export);
m.Lock();
await Until(() => !m.Running.Contains("import"), "an import cut short by a lock");
// Locked while the file is read, nothing is sent and nothing said; once sent, the lock screen says what happened.
Check(m.Banner == null || m.Banner.Contains("locked during the import") || m.Banner.Contains("before it locked"), "never shows an error for it");
m.DismissBanner();
await m.Unlock(m.Known[0], password);
var parts = await m.ImportPreview(acct, ImportFormat.Bitwarden, export);
Check(parts.Length == 1 && parts[0].Name == "" && parts[0].Items > 0 && !Imports.Named(parts[0]) && Imports.NewVaults(parts).Length == 0, "the preview reads the file: a Bitwarden export has no vault names, so it goes to the default vault");
var tooBig = Path.Combine(dir, "big.json");
using (var big = File.Create(tooBig)) big.SetLength(Imports.Max + 1);
var bigError = "";
try { await m.ImportPreview(acct, ImportFormat.Bitwarden, tooBig); } catch (Exception x) { bigError = Text.Error(x); }
File.Delete(tooBig);
Check(bigError.Contains("over 1 GB"), "a file over 1 GB isn't read");
var inOffice = m.Core.Items(acct, work.Id, "", false).Length;
(ImportResult? R, string? Error)? ended = null;
var watching = new ImportWatch();
m.Import(acct, ImportFormat.Bitwarden, export, work.Id, watching, (r, e) => { ended = (r, e); return true; });
await Until(() => ended != null, "importing into one vault");
Check(ended?.R is { Stopped: false } done && m.Core.Items(acct, work.Id, "", false).Length == inOffice + done.Items && done.Items == parts[0].Items, "puts every item into the chosen vault");
Check(watching.Step is { Stage: ImportStage.Sync } && m.Toast?.Message.StartsWith("Imported ") != true, "tells the watch how it goes, and the dialog says the end rather than a toast");
var stopper = new ImportWatch();
stopper.Stop();
ended = null;
var before = m.Core.Items(null, null, "", false).Length;
m.Import(acct, ImportFormat.Bitwarden, export, null, stopper, (r, e) => { ended = (r, e); return true; });
await Until(() => ended != null, "an import stopped before its first item");
Check(ended?.R is { Stopped: true, Items: 0 } && m.Core.Items(null, null, "", false).Length == before, "imports nothing and says it stopped");
ended = null;
m.Import(acct, ImportFormat.Bitwarden, Path.Combine(dir, "gone.json"), null, new ImportWatch(), (r, e) => { ended = (r, e); return true; });
await Until(() => ended != null, "an import whose file is gone");
Check(ended is { R: null, Error: { } gone } && gone.StartsWith("Couldn't read that file") && m.Banner == null, "says so in the dialog, not on the banner");
ended = null;
m.Import(acct, ImportFormat.Bitwarden, export, null, new ImportWatch(), (r, e) => { ended = (r, e); return true; });
m.Lock();
await Until(() => !m.Importing, "an import from the dialog cut short by a lock");
Check(ended == null && (m.Banner == null || m.Banner.Contains("locked during the import") || m.Banner.Contains("before it locked")), "leaves the dialog (closed by the lock) out, and says what happened on the banner");
m.DismissBanner();
await m.Unlock(m.Known[0], password);
ImportPart Part(string name, string? to) => new(name, 1, 0, 0, to);
ImportPart[] fileParts = [Part("Personal", null), Part("Work", null), Part("work", null), Part("", null), Part("Shared", null), Part("Family", "v1")];
Check(Imports.NewVaults(fileParts).SequenceEqual(["Work", "Shared"]), "each new vault once, as the import makes it");
Check(Imports.Gather(fileParts, x => Imports.Named(x) ? (x.Name, ImportTo.New) : (L("Your default vault"), ImportTo.Default)).Select(o => (o.Name, o.Items)).SequenceEqual([("Your default vault", 2UL), ("Work", 2UL), ("Shared", 1UL), ("Family", 1UL)])
    && Imports.Same("Work", "wORK") && !Imports.Same("Ärzte", "ärzte"), "the end gathers what went to the same vault, matching names as the import does");
Check(Imports.AndList(["Work", "Shared", "Home"]) == "Work, Shared and Home" && Imports.Button(2, null) == "Create 2 vaults and import" && Imports.Button(0, null) == "Import" && Imports.Button(2, "Family") == "Import into Family", "the Import button says what it does");
Check(Imports.Goes(Part("Work", null), "Work", ImportTo.New) == "1 item → new vault Work" && Imports.Counts(3, 2, 2048) == "3 items, 2 attachments (2 KB)", "each vault's line says where it goes");
ImportStep Step(ImportStage stage, uint done, uint total, ulong bytes) => new(stage, done, total, bytes, 100, "");
ImportStep[] steps = [Step(ImportStage.Vaults, 0, 2, 0), Step(ImportStage.Vaults, 2, 2, 0), Step(ImportStage.Items, 5, 10, 0), Step(ImportStage.Attachments, 1, 3, 40), Step(ImportStage.Attachments, 3, 3, 100), Step(ImportStage.Sync, 1, 2, 0), Step(ImportStage.Sync, 2, 2, 0)];
var fill = steps.Select(x => Imports.Fraction(x, true, true)).ToArray();
Check(fill.Zip(fill.Skip(1)).All(z => z.First <= z.Second) && fill[0] == 0 && fill[^1] == 1 && Imports.Fraction(Step(ImportStage.Sync, 2, 2, 0), false, false) == 1, "the bar only fills, from empty to full");
Check(Imports.Status(steps[2]) == "Saving items 5 of 10" && Imports.Status(Step(ImportStage.Items, 412, 1252, 0)) == "Saving items 412 of 1,252" && Imports.Status(steps[5] with { Vault = "Work" }) == "Syncing Work…"
    && Imports.Status(steps[3]) == "Uploading attachments 1 of 3 (40 B of 100 B)", "the status line counts what it's doing");
Check(Imports.Stopped(0, []) == "Nothing was imported. You can import this file again." && Imports.Stopped(3, ["Work"]).StartsWith("They're in your vaults. It made the vault Work. Importing this file again would add them twice"), "a stop says what's there and whether to import again");

await m.Save(acct, vault, null, Ffi.NewItemId(), Ffi.ItemTemplate("login") with { Title = "Forum", Password = "password1" });
var weak = new ItemRef(acct, vault, Ffi.NewItemId());
await m.Save(acct, vault, null, weak.Item, Ffi.ItemTemplate("login") with { Title = "Shop", Password = "password1", Urls = ["http://shop.example"] });
var w = m.Watch.FirstOrDefault(x => x.Id == weak.Item);
Check(w != null && w.Findings.Contains(Finding.Weak) && w.Findings.Contains(Finding.Reused) && w.Findings.Contains(Finding.Unsecured) && w.ReusedWith == 1, "Watchtower finds a weak, reused password on an http site");
Check(m.Reused.First(g => g.Items.Any(i => i.Id == weak.Item)) is { Same.Length: 0 } reused && reused.Items.Select(i => i.Title).SequenceEqual(["Forum", "Shop"]), "a reused password lists its items; two logins of their own aren't offered as one");
ItemData? editing = null;
m.ChangePassword(weak, d => editing = d);
await Until(() => editing != null, "Change");
Check(editing!.Password != "password1" && m.Item(weak)!.Password == "password1" && m.Item(weak)!.PasswordHistory.Any(p => p.Password == editing.Password),
    "keeps a new password in the item's history before the editor opens with it");

// Item History: what each save changed, an earlier version, Restore by its date.
var router = new ItemRef(acct, vault, Ffi.NewItemId());
await m.Save(acct, vault, null, router.Item, Ffi.ItemTemplate("login") with { Title = "Router", Password = "correct-horse-battery-staple-9", Urls = ["https://192.168.1.1"] });
await m.Save(acct, vault, router.Item, router.Item, m.Item(router)! with { Title = "Home router", Password = "correct-horse-battery-staple-10" });
var hist = m.Core.ItemHistory(acct, vault, router.Item);
Check(hist.Length == 2 && hist[0].Version == null && hist[1].Version == 0 && hist[1].Changes.SequenceEqual(["Created"])
    && hist[0].Changes.Contains("Renamed from “Router”") && hist[0].Changes.Contains("Password changed"), "History says what each save changed, the oldest as Created");
Check(Text.Change("Password changed") == "Password changed" && Text.Change("3 websites added") == "3 websites added" && Text.Change("Something new") == "Something new"
    && Text.ChangeTemplate("+3 websites added") == ("{what} added", "what", "+3 websites") && Text.ChangeTemplate("Tag #x added") == ("Tag #{tag} added", "tag", "x")
    && Text.ChangeTemplate("Renamed from “Big “Bank””") == ("Renamed from “{title}”", "title", "Big “Bank”") && Text.ChangeTemplate("Something new") == null,
    "History's lines are read by the core's templates");
// client/src/changes.rs isn't exported to C#, so Text keeps a copy of its tables: a line added there must come here too.
string[] RustTable(string name) => System.Text.RegularExpressions.Regex.Matches(File.ReadAllText("client/src/changes.rs").Split($"const {name}:")[1].Split("];")[0], "\"([^\"]*)\"").Select(x => x.Groups[1].Value).ToArray();
Check(Text.ChangeLines.SequenceEqual(RustTable("FIXED")) && Text.ChangeTemplates.SequenceEqual(RustTable("TEMPLATES")), "History's tables are client/src/changes.rs's");
Check(m.Core.ItemVersion(acct, vault, router.Item, 0).Title == "Router", "an earlier version reads as it was");
var restored = false;
m.RestoreVersion(router, m.Item(router)!.History[0].Updated, () => restored = true);
await Until(() => restored && m.Item(router)!.Title == "Router" && m.Item(router)!.History.Any(v => v.Title == "Home router"), "Restore brings back the version by its date");
Check(m.Toast?.Message == "Version restored", "and says so");

// Dismissing the two-factor finding, with Undo, and Show again.
WatchItem? TwoFactor(WatchItem[] l) => l.FirstOrDefault(x => x.Id == router.Item && x.Findings.Contains(Finding.NoTwoFactor));
Check(TwoFactor(m.Watch) != null && TwoFactor(m.Dismissed) == null, "a login without a one-time code gets the two-factor finding");
var routerVersions = m.Item(router)!.History.Length;
m.Dismiss(Finding.NoTwoFactor, router, "Router", true);
await Until(() => TwoFactor(m.Watch) == null && TwoFactor(m.Dismissed) != null, "Dismiss moves it to the dismissed ones");
await Until(() => m.Toast?.Message == "Stopped suggesting two-factor for Router" && m.Toast.Undo != null, "with Undo on the toast");
Check(m.Item(router)!.History.Length == routerVersions, "dismissing makes no new version");
m.Toast!.Undo!();
await Until(() => TwoFactor(m.Watch) != null && TwoFactor(m.Dismissed) == null, "Undo shows it again");

// Copies of one login: dismissed as a group, then merged into the one kept.
var copyA = new ItemRef(acct, vault, Ffi.NewItemId());
var copyB = new ItemRef(acct, vault, Ffi.NewItemId());
await m.Save(acct, vault, null, copyA.Item, Ffi.ItemTemplate("login") with { Title = "Wiki", Username = "alice", Password = "correct-horse-battery-staple-11", Urls = ["https://wiki.example"] });
await m.Save(acct, vault, null, copyB.Item, Ffi.ItemTemplate("login") with { Title = "Wiki copy", Username = "alice", Password = "correct-horse-battery-staple-12", Urls = ["https://wiki.example"], Notes = "The old one" });
DuplicateGroup? Group() => m.Duplicates.FirstOrDefault(g => g.Items.Any(i => i.Id == copyA.Item));
Check(Group() is { PasswordsDiffer: true, Items.Length: 2 }, "two logins for one account on one site are a group of copies");
m.Dismiss(Finding.Duplicate, copyA, "Wiki", true, [copyA.Item, copyB.Item]);
await Until(() => Group() == null && m.Dismissed.Count(x => x.Findings.Contains(Finding.Duplicate)) == 2 && m.Toast is { Message: "Dismissed for Wiki", Undo: not null } && !m.Running.Contains("dismiss/" + copyA.Key), "Dismiss hides the group, with Undo");
m.Toast!.Undo!();
await Until(() => Group() != null, "Undo brings the group back");
Check(m.MergePreview([copyA, copyB]) is { PasswordsDiffer: true, Rows.Length: 2 }, "what a merge would do");
m.Merge([.. Group()!.Items.Where(i => i.Id != copyA.Item)], Group()!.Items.First(i => i.Id == copyA.Item));
await Until(() => Group() == null && m.Toast?.Message == "Merged into Wiki", "Merge makes one item of them");
Check(m.Item(copyA)! is { Password: "correct-horse-battery-staple-11" } kept && kept.Notes.EndsWith("The old one") && kept.PasswordHistory.Any(h => h.Password == "correct-horse-battery-staple-12")
    && m.Core.Items(acct, vault, "", false).All(i => i.Id != copyB.Item), "the one kept has its own password, the other's notes, and its password in the history");

// One login in two vaults: no group of copies, but a reused password's, which offers to merge them.
var twin = new ItemRef(acct, work.Id, Ffi.NewItemId());
await m.Save(acct, work.Id, null, twin.Item, m.Item(copyA)! with { Title = "Wiki twin" });
Check(Group() == null && m.Reused.First(g => g.Items.Any(i => i.Id == copyA.Item)) is { Items.Length: 2, Same.Length: 2 } pair && pair.Same[0].Id == twin.Item, "one login in two vaults shares its password, and can be merged");
m.Merge([m.Items.First(i => i.Id == twin.Item)], m.Items.First(i => i.Id == copyA.Item));
await Until(() => m.Reused.All(g => g.Items.All(i => i.Id != copyA.Item)) && !m.Running.Contains(Model.Merging), "merged, the group goes");

// Merge… for picked items: one type only, across vaults, with the other in Recently Deleted of its own vault.
var copyC = new ItemRef(acct, work.Id, Ffi.NewItemId());
await m.Save(acct, work.Id, null, copyC.Item, Ffi.ItemTemplate("login") with { Title = "Wiki at work", Username = "alice.work", Password = "correct-horse-battery-staple-13", Urls = ["https://wiki.example"] });
Check(m.MergeOff([copyA, doc]) == "Only items of the same type can be merged." && m.MergeOff([copyA, copyC]) == null, "Merge… says why it's off");
m.Merge([m.Items.First(i => i.Id == copyC.Item)], m.Items.First(i => i.Id == copyA.Item));
await Until(() => m.Item(copyC)?.Trashed > 0 && !m.Running.Contains(Model.Merging), "Merge… across vaults leaves the other in Recently Deleted");
Check(m.Item(copyA)!.PasswordHistory.Any(h => h.Password == "correct-horse-battery-staple-13") && m.Item(copyC)!.Password == "correct-horse-battery-staple-13", "with nothing lost");

// Related items and item links.
var wikiLink = Ffi.ItemLink(copyA.Vault, copyA.Item);
m.SetRelated(copyA, router.Item, true);
await Until(() => m.Core.RelatedItems(acct, vault, copyA.Item).Any(i => i.Id == router.Item) && m.Core.RelatedItems(acct, vault, router.Item).Any(i => i.Id == copyA.Item), "a related item shows at both ends");
m.SetRelated(router, copyA.Item, false);
await Until(() => m.Core.RelatedItems(acct, vault, copyA.Item).Length == 0, "and comes off from either end");
m.CopyLink(copyA);
Check(clip.Text == wikiLink && !clip.Sensitive && m.Toast!.Message.StartsWith("Link copied"), "Copy item link");
m.OpenLink(wikiLink);
Check(m.TakeLink()?.Id == copyA.Item && m.Link == null && m.TakeLink() == null, "an item link leads to its item, once");
m.DismissBanner();
foreach (var bad in new[] { "plaintext:", "plaintext://item/" + vault, wikiLink + "?reveal=1", "https://example.org/", "plaintext://item/../../x" })
{
    m.OpenLink(bad);
    Check(m.Link == null && m.Banner?.StartsWith("That isn’t a link") == true, $"not an item link: {bad}");
    m.DismissBanner();
}
m.OpenLink(Ffi.ItemLink(vault, Ffi.NewItemId()));
Check(m.TakeLink() == null && m.Link != null && m.Syncing, "an item this PC doesn't have: a sync looks for it");
await Until(() => !m.Syncing, "which ends");
Check(m.TakeLink() == null && m.Link == null && m.Banner?.StartsWith("That link’s item isn’t in your vaults here") == true, "then it says so");
m.DismissBanner();
Check(Model.LinkIn($"\"C:\\Apps\\Plaintext.exe\" \"{wikiLink}\"") == wikiLink && Model.LinkIn("Plaintext.exe -PluginActivated") == null, "the link in the arguments the zip's copy starts with");

// One-time code links (a site's Open in authenticator app).
var codeLink = "otpauth://totp/Plaintext:alice%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=Wiki";
Check(Model.LinkIn($"\"C:\\Apps\\Plaintext.exe\" \"{codeLink}\"") == codeLink, "a code's link in the arguments, whole, though it names Plaintext");
m.OpenLink(codeLink);
Check(m.TakeCode() == codeLink && m.Link == null && m.TakeCode() == null && m.Banner == null, "a code's link asks for its login, once");
Check(m.Core.CodeLogins(codeLink, "")[0].Id == copyA.Item && m.Core.CodeLogins(codeLink, "router") is var others && others.Any(i => i.Id == router.Item) && others.All(i => i.Id != copyA.Item), "the site's login first, and any other by a search");
m.OpenLink(wikiLink);
Check(m.TakeCode() == null && m.TakeLink()?.Id == copyA.Item, "an item link isn't a code's");
foreach (var bad in new[] { "otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP", "OTPAUTH:", "otpauth://totp/x?secret=1" })
{
    m.OpenLink(bad);
    Check(m.Link == null && m.Banner == "That isn't a one-time code setup.", $"not a code's link: {bad}");
    m.DismissBanner();
}

m.SetFilter(new Filter.Vault(acct, work.Id));
var check = await m.LeaveCheck(acct, work.Id);
Check(check?.Name == "Office" && Text.Deletes(check) && Text.LeaveWarning(work.Id, check).Contains("deleted for good, with everything in it"), "leaving asks first, saying what goes");
Check(Text.LeaveWarning(work.Id, check! with { Others = ["bob", "carol"] }).Contains("keeps access: bob, carol.") && Text.LeaveWarning(work.Id, check! with { Others = null }).Contains("If nobody else uses it"), "it names who keeps the vault, and says so when it can't tell");
m.Leave(acct, work.Id, check!.Name, true);
await Until(() => m.Vault(acct, work.Id) == null, "leaving the vault");
// The toast comes after the reload that drops the vault, so wait for it rather than check it once.
await Until(() => m.Filter is Filter.All && m.Toast?.Message == "Deleted Office" && m.Item(doc) == null, "the list goes back to all items, without its items");
m.SetFilter(new Filter.Vault(acct, work.Id));
Check(m.Filter is Filter.All, "and so does a list whose vault is gone, as after signing out of its account");

// ----- Passkeys (the Windows provider's CTAP2 messages) -----
// Requests as Windows 11 25H2 sent them to the plugin on a test PC.
var mc = Ctap.ParseMakeCredential(Convert.FromHexString("A5015820D8A9C0D3BB6693D04405A190C1101BA121881742F9F2FF83892080D820C3C42F02A26269646B776562617574686E2E696F646E616D656B576562417574686E2E696F03A36269645818616C6963652D363339333138333939393734363333333333646E616D656B77313331342D616C6963656B646973706C61794E616D656B77313331342D616C6963650481A263616C672664747970656A7075626C69632D6B657907A262726BF5627576F5"));
Check(mc.RpId == "webauthn.io" && mc.RpName == "WebAuthn.io" && mc.UserName == "w1314-alice" && Encoding.UTF8.GetString(mc.UserId) == "alice-639318399974633333"
    && mc.ClientDataHash.Length == 32 && mc.Es256 && mc.Exclude.Count == 0, "Windows' authenticatorMakeCredential parses");
var excluded = Ctap.ParseMakeCredential(Convert.FromHexString("A6015820D86C820D661DE3949A8DA760DBA7BDFAE4A9EE7052AF83C08F806DB15C1D798802A26269646B776562617574686E2E696F646E616D656B576562417574686E2E696F03A36269645818616C6963652D363339333138343334363038313637393334646E616D656B77313331342D616C6963656B646973706C61794E616D656B77313331342D616C6963650481A263616C672664747970656A7075626C69632D6B65790581A2626964507E607F54D863AA8F2EB4D126A49A5B1864747970656A7075626C69632D6B657907A262726BF5627576F5"));
Check(excluded.Exclude.Count == 1 && Convert.ToHexString(excluded.Exclude[0]) == "7E607F54D863AA8F2EB4D126A49A5B18", "with its exclude list");
var ga = Ctap.ParseGetAssertion(Convert.FromHexString("A4016B776562617574686E2E696F02582023FB7E4CA4B352B27BB4DBB2B1A3653901F2D4E9C8C194BCC638B554961CA5490381A262696450D208F5139F6CD9901CFAF92272F347B564747970656A7075626C69632D6B657905A2627570F5627576F5"));
Check(ga.RpId == "webauthn.io" && ga.ClientDataHash.Length == 32 && ga.Allow.Count == 1 && Convert.ToHexString(ga.Allow[0]) == "D208F5139F6CD9901CFAF92272F347B5", "Windows' authenticatorGetAssertion parses, allow list included");
Check(ga.Prf.Salts(ga.Allow[0]).Length == 0, "which asks for no PRF output");
// The extensions Windows puts in for a site's prf: the salts hashed already, for any passkey or for one.
byte[] Asking(string extensions) => Convert.FromHexString("A3016B776562617574686E2E696F025820" + new string('0', 64) + "04" + extensions);
string Hex32(int b) => string.Concat(Enumerable.Repeat(b.ToString("X2"), 32));
var salted = Ctap.ParseGetAssertion(Asking("A163707266A1646576616CA26566697273745820" + Hex32(1) + "667365636F6E645820" + Hex32(2))).Prf.Salts([9]);
Check(salted.Length == 2 && salted[0].All(b => b == 1) && salted[1].All(b => b == 2), "a prf eval's two salts");
var each = Ctap.ParseGetAssertion(Asking("A163707266A2646576616CA16566697273745820" + Hex32(1) + "706576616C427943726564656E7469616CA14109A16566697273745820" + Hex32(3))).Prf;
Check(each.Salts([9]).Single()[0] == 3 && each.Salts([8]).Single()[0] == 1, "evalByCredential's before eval's");
Check(Ctap.ParseGetAssertion(Asking("A163707266A1646576616C07")).Prf.Salts([9]).Length == 0, "one that doesn't read asks for nothing, and the sign-in goes on");
Check(Ctap.ParseGetAssertion(Convert.FromHexString("A3016B776562617574686E2E696F025820E72908CE942EDFAB444DA9A1AECEE8DC72852972A7B57A7D05CBF29EAD50E4F005A2627570F5627576F5")).Allow.Count == 0, "and without one (a discoverable sign-in)");
var rs256Only = new System.Formats.Cbor.CborWriter();
rs256Only.WriteStartMap(4);
rs256Only.WriteInt32(1); rs256Only.WriteByteString(new byte[32]);
rs256Only.WriteInt32(2); rs256Only.WriteStartMap(1); rs256Only.WriteTextString("id"); rs256Only.WriteTextString("example.com"); rs256Only.WriteEndMap();
rs256Only.WriteInt32(3); rs256Only.WriteStartMap(1); rs256Only.WriteTextString("id"); rs256Only.WriteByteString([1]); rs256Only.WriteEndMap();
rs256Only.WriteInt32(4); rs256Only.WriteStartArray(1); rs256Only.WriteStartMap(2); rs256Only.WriteTextString("alg"); rs256Only.WriteInt32(-257); rs256Only.WriteTextString("type"); rs256Only.WriteTextString("public-key"); rs256Only.WriteEndMap(); rs256Only.WriteEndArray();
rs256Only.WriteEndMap();
Check(!Ctap.ParseMakeCredential(rs256Only.Encode()).Es256, "a site that takes only RS256 isn't offered ES256");
var tricky = new System.Formats.Cbor.CborWriter();
tricky.WriteStartMap(3);
tricky.WriteInt32(1); tricky.WriteByteString(new byte[32]);
tricky.WriteInt32(2); tricky.WriteStartMap(1); tricky.WriteTextString("id"); tricky.WriteTextString("webauthn.io"); tricky.WriteEndMap();
tricky.WriteInt32(3); tricky.WriteStartMap(2); tricky.WriteTextString("id"); tricky.WriteByteString([1]); tricky.WriteTextString("name"); tricky.WriteTextString("al\u202Eice\nÅsa 🙂"); tricky.WriteEndMap();
tricky.WriteEndMap();
Check(Ctap.ParseMakeCredential(tricky.Encode()).UserName == "aliceÅsa 🙂", "a user's name can't reorder or break the prompt's line");
try { Ctap.ParseGetAssertion([0xa0]); Check(false, "a request without its rpId is refused"); }
catch (System.Formats.Cbor.CborContentException) { Check(true, "a request without its rpId is refused"); }
Check(Convert.ToHexString(Ctap.Info(Guid.Empty, false)) == "A50182684649444F5F325F30684649444F5F325F3103500000000000000000000000000000000004A362726BF5627570F5627576F5098168696E7465726E616C0A81A263616C672664747970656A7075626C69632D6B6579"
    && Convert.ToHexString(Ctap.Info(Guid.Empty, true)) == "A60182684649444F5F325F30684649444F5F325F3102816370726603500000000000000000000000000000000004A362726BF5627570F5627576F5098168696E7465726E616C0A81A263616C672664747970656A7075626C69632D6B6579",
    "authenticatorGetInfo, as Windows took it");

// Replies from real passkeys, checked as a site would.
var place = m.Core.PasskeyPlaces("webauthn.io", "WebAuthn.io", "alice", "uh-1"u8.ToArray(), "").First();
Check(place.Picked && place.Item.Length == 0 && place.Title == "WebAuthn.io" && place.Others.Length == 0, "with nothing saved for the site, a new passkey goes into a new login");
var made = await m.Call(c => c.PasskeyRegister(place, "webauthn.io", "WebAuthn.io", "alice", "uh-1"u8.ToArray(), []));
var mcReply = new System.Formats.Cbor.CborReader(Ctap.MakeCredentialReply(made.AttestationObject, true), System.Formats.Cbor.CborConformanceMode.Ctap2Canonical);
mcReply.ReadStartMap();
Check(mcReply.ReadInt32() == 1 && mcReply.ReadTextString() == "none" && mcReply.ReadInt32() == 2, "the makeCredential reply is {1: \"none\", 2: authData, 3: {}} in CTAP2 canonical form");
var authData = mcReply.ReadByteString();
Check(mcReply.ReadInt32() == 3 && mcReply.ReadStartMap() == 0, "with an empty attStmt");
mcReply.ReadEndMap();
Check(mcReply.ReadInt32() == 6 && Convert.ToHexString(mcReply.ReadEncodedValue().Span) == "A163707266A167656E61626C6564F5", "and says it can do PRF");
Check(Ctap.MakeCredentialReply(made.AttestationObject, false)[0] == 0xa3, "unless Windows would drop its results");
var credId = authData[55..(55 + made.CredentialId.Length)];
Check(credId.SequenceEqual(made.CredentialId) && authData[..32].SequenceEqual(SHA256.HashData("webauthn.io"u8)), "its authData holds the new credential for the site");
var cose = authData[(55 + credId.Length)..];
using var site = ECDsa.Create(new ECParameters { Curve = ECCurve.NamedCurves.nistP256, Q = new ECPoint { X = cose[10..42], Y = cose[45..77] } });
var pk = m.Core.PasskeysFor("webauthn.io").Single(p => p.CredentialId.SequenceEqual(made.CredentialId));
var cdh = SHA256.HashData("{\"type\":\"webauthn.get\"}"u8);
var signed = await m.Call(c => c.PasskeyAssert(pk.AccountId, pk.VaultId, pk.ItemId, "webauthn.io", pk.CredentialId, cdh, salted));
var gaReply = new System.Formats.Cbor.CborReader(Ctap.GetAssertionReply(pk.CredentialId, signed.AuthenticatorData, signed.Signature, signed.UserHandle, pk.UserName, signed.Prf), System.Formats.Cbor.CborConformanceMode.Ctap2Canonical);
gaReply.ReadStartMap();
gaReply.ReadInt32(); gaReply.ReadStartMap(); gaReply.ReadTextString(); var replyId = gaReply.ReadByteString(); gaReply.ReadTextString(); var type = gaReply.ReadTextString(); gaReply.ReadEndMap();
gaReply.ReadInt32(); var replyAd = gaReply.ReadByteString();
gaReply.ReadInt32(); var sig = gaReply.ReadByteString();
gaReply.ReadInt32(); gaReply.ReadStartMap(); gaReply.ReadTextString(); var handle = gaReply.ReadByteString(); gaReply.ReadTextString(); var name = gaReply.ReadTextString(); gaReply.ReadEndMap();
Check(signed.Prf.Length == 2 && gaReply.ReadInt32() == 8 && Convert.ToHexString(gaReply.ReadEncodedValue().Span)
    == "A163707266A167726573756C7473A26566697273745820" + Convert.ToHexString(signed.Prf[0]) + "667365636F6E645820" + Convert.ToHexString(signed.Prf[1]), "the getAssertion reply carries the PRF outputs");
Check(Ctap.GetAssertionReply(pk.CredentialId, signed.AuthenticatorData, signed.Signature, signed.UserHandle, pk.UserName, [])[0] == 0xa4, "and nothing of the kind when there are none");
gaReply.ReadEndMap();
Check(replyId.SequenceEqual(made.CredentialId) && type == "public-key" && Encoding.UTF8.GetString(handle) == "uh-1" && name == "alice", "the getAssertion reply names the credential and the user");
Check(site.VerifyData((byte[])[.. replyAd, .. cdh], sig, HashAlgorithmName.SHA256, DSASignatureFormat.Rfc3279DerSequence), "and its signature verifies with the key the site saved");

// A paired browser's passkeys, where Windows can't call Plaintext for them (ClientPasskeys.cs).
{
    static string B64(byte[] b) => Convert.ToBase64String(b).TrimEnd('=').Replace('+', '-').Replace('/', '_');
    static byte[] Un(JsonNode? s) => Convert.FromBase64String(s!.GetValue<string>().Replace('-', '+').Replace('_', '/') + new string('=', (4 - s!.GetValue<string>().Length % 4) % 4));
    var edge = new { id = new string('9', 32), secret = new string('e', 64) };
    Pair("Edge", edge);
    Clients.Wait = TimeSpan.FromSeconds(2);
    var turn = 0;
    var challenge = B64("a challenge"u8.ToArray());
    Task<JsonObject> Get(string page = "https://webauthn.io/", string? rp = null, string[]? allow = null, bool active = false, string? request = null, object? prf = null, object? pick = null, string? top = null) =>
        clients.Answer(JsonSerializer.SerializeToNode(new { action = "passkeyGet", client = edge, page, top, rpId = rp ?? "webauthn.io", challenge, allow = allow ?? [], active, request = request ?? $"g{++turn}", prf, pick }));
    Task<JsonObject> Create(string user, string[]? exclude = null, int alg = -7, string? attachment = null, string? request = null) =>
        clients.Answer(JsonSerializer.SerializeToNode(new { action = "passkeyCreate", client = edge, page = "https://webauthn.io/", rp = new { id = "webauthn.io", name = "WebAuthn.io" }, user = new { id = B64(Encoding.UTF8.GetBytes("h-" + user)), name = user, displayName = user }, challenge, algs = new[] { alg }, attachment, exclude = exclude ?? [], active = false, request = request ?? $"c{++turn}", prf = new { eval = new { first = B64("salt"u8.ToArray()) } } }));

    Check(Ask(new { action = "status", client = edge })["ok"]!["passkeys"]!.GetValue<bool>() == false && Err(await Get()) == "passkeys_off" && !Ask(new { action = "passkeyAvailable", client = edge })["ok"]!.GetValue<bool>(), "where Windows calls Plaintext for passkeys itself, a paired browser's aren't answered");
    prompts.AnswersPasskeys = true;
    Check(Ask(new { action = "status", client = edge })["ok"]!["passkeys"]!.GetValue<bool>() && Ask(new { action = "passkeyAvailable", client = edge })["ok"]!.GetValue<bool>(), "the portable app tells the extension it answers passkeys");

    var askedThen = prompts.Asked.Count;
    Check(Err(await Get("https://example.com/", "example.com")) == "none" && prompts.Asked.Count == askedThen, "a site without one here goes to the browser's own prompt, unasked");
    Check(Err(await Get("https://evil.example/")) == "refused" && Err(await Get("http://webauthn.io/")) == "refused", "another site, or one without https, can't use them");
    Check(Err(await Get(allow: [B64([1, 2, 3])])) == "none" && Err(await Get(allow: ["!"])) == "refused" && prompts.Asked.Count == askedThen, "nor does an allow list naming others match, or one that doesn't read allow any");

    var got = (await Get(allow: [B64(pk.CredentialId)], prf: new { eval = new { first = B64("salt"u8.ToArray()) } }))["ok"]!;
    var client = Un(got["clientDataJSON"]);
    Check(prompts.Asked[^1].Contains("webauthn.io") && prompts.Asked[^1].Contains("alice") && prompts.Asked[^1].Contains("Edge") && prompts.Verified[^1], "a sign-in asks, naming the site, the user and the browser, with Windows Hello");
    Check(Encoding.UTF8.GetString(client) == $"{{\"type\":\"webauthn.get\",\"challenge\":\"{challenge}\",\"origin\":\"https://webauthn.io\",\"crossOrigin\":false}}" && Un(got["credentialId"]).SequenceEqual(pk.CredentialId) && Un(got["userHandle"]).SequenceEqual("uh-1"u8.ToArray()) && Un(got["prf"]!["results"]!["first"]).Length == 32, "and answers as the browser would");

    // A frame in another site's page: the prompt names both, and so does what the site checks.
    var framed = Encoding.UTF8.GetString(Un((await Get(top: "https://shop.example/pay"))["ok"]!["clientDataJSON"]));
    Check(framed.EndsWith("\"origin\":\"https://webauthn.io\",\"crossOrigin\":true,\"topOrigin\":\"https://shop.example\"}") && prompts.Asked[^1].Contains("shop.example") && prompts.Asked[^1].Contains("webauthn.io") && Err(await Get(top: "http://shop.example/")) == "refused", "a frame in another site's page asks naming both");

    // Made, then used: the site checks the signature with the key it was given.
    prompts.Place = r => m.Core.PasskeyPlaces(r.RpId, r.RpName, r.UserName, r.UserHandle, "").First(x => x.Item.Length == 0);
    var fresh = (await Create("bob"))["ok"]!;
    Check(prompts.Asked[^1].StartsWith("bob on webauthn.io") && fresh["publicKeyAlgorithm"]!.GetValue<int>() == -7 && fresh["prf"]!["enabled"]!.GetValue<bool>() && Un(fresh["attestationObject"]).Length > 100, "a new passkey asks where it goes and is saved");
    using (var theirs = ECDsa.Create())
    {
        theirs.ImportSubjectPublicKeyInfo(Un(fresh["publicKey"]), out _);
        var use = (await Get(allow: [fresh["credentialId"]!.GetValue<string>()]))["ok"]!;
        Check(theirs.VerifyData((byte[])[.. Un(use["authenticatorData"]), .. SHA256.HashData(Un(use["clientDataJSON"]))], Un(use["signature"]), HashAlgorithmName.SHA256, DSASignatureFormat.Rfc3279DerSequence), "and signs in to the site that has its public key");
    }
    askedThen = prompts.Asked.Count;
    Check(Err(await Create("bob", alg: -257)) == "none" && Err(await Create("bob", attachment: "cross-platform")) == "none" && prompts.Asked.Count == askedThen, "one Plaintext can't make, or that must be on a security key, goes to the browser");
    Check(Err(await Create("bob", exclude: [fresh["credentialId"]!.GetValue<string>()])) == "exists" && prompts.Asked.Count == askedThen + 1, "one the site has already is said to exist once the person saw it");
    prompts.Yes = false;
    Check(Err(await Get()) == "not_allowed" && Err(await Create("carol")) == "not_allowed" && Err(await Create("bob", exclude: [fresh["credentialId"]!.GetValue<string>()])) == "not_allowed" && !m.Core.PasskeysFor("webauthn.io").Any(k => k.UserName == "carol"), "a no tells the page no, and saves nothing");
    prompts.Yes = true;

    // The list a browser gets says which passkeys the page could ask for.
    JsonNode[] Listed(string? page) => [.. Ask(new { action = "list", page, client = edge })["ok"]!["rows"]!.AsArray().Select(x => x!)];
    static int Keys(JsonNode row) => row["passkeys"]!.AsArray().Count;
    var keyed = Listed("https://webauthn.io/login").Where(x => Keys(x) > 0).ToArray();
    var offered = keyed.SelectMany(x => x["passkeys"]!.AsArray()).ToArray();
    Check(offered.Length == m.Core.PasskeysFor("webauthn.io").Length && offered.Any(k => Un(k!["credential"]).SequenceEqual(pk.CredentialId) && k["user"]!.GetValue<string>() == "alice" && k["rp"]!.GetValue<string>() == "webauthn.io"), "the list names the site's passkeys");
    Check(Listed("https://example.com/").Concat(Listed(null)).All(x => Keys(x) == 0), "and none for another site, or for no page");
    var bobs = m.Core.PasskeysFor("webauthn.io").Single(k => k.UserName == "bob");
    await m.Call(c => c.PutItem(bobs.AccountId, bobs.VaultId, bobs.ItemId, c.Item(bobs.AccountId, bobs.VaultId, bobs.ItemId) with { Urls = [] }));
    var under = Listed("https://webauthn.io/");
    var firstOther = Array.FindIndex(under, x => Keys(x) == 0 && !x["here"]!.GetValue<bool>());
    Check(under.Any(x => Keys(x) > 0 && !x["here"]!.GetValue<bool>()) && firstOther > 0 && under[firstOther..].All(x => Keys(x) == 0), "an item whose passkey works there but whose login doesn't fill comes right after the logins that do");

    // One the person picked in that list.
    object Pick(PasskeyInfo k, bool seen = true) => new { account = k.AccountId, vault = k.VaultId, id = k.ItemId, credential = B64(k.CredentialId), seen };
    bool By(JsonObject? reply, PasskeyInfo k) => reply?["ok"] is { } ok && Un(ok["credentialId"]).SequenceEqual(k.CredentialId);
    askedThen = prompts.Asked.Count;
    foreach (var k in new[] { pk, bobs }) Check(By(await Get(pick: Pick(k)), k) && prompts.Asked[^1].Contains(k.UserName), $"picked on the page, {k.UserName}'s passkey is the only one asked about");
    Check(prompts.Asked.Count == askedThen + 2, "each with the usual prompt");
    m.Store.TrustsPickedPasskeys = true;
    var leftBefore = prompts.Left;
    Check(By(await Get(pick: Pick(pk)), pk) && By(await Get(pick: Pick(bobs), allow: [B64(pk.CredentialId), B64(bobs.CredentialId)]), bobs) && prompts.Asked.Count == askedThen + 2 && prompts.Left == leftBefore, "with the setting on, the one picked signs in unasked, the window left alone");
    Check(By(await Get(pick: Pick(pk, seen: false)), pk) && prompts.Asked.Count == askedThen + 3, "but not where the browser can't tell whether the list was covered (Firefox)");
    askedThen++;
    Check(By(await Get(pick: Pick(pk), top: "https://shop.example/"), pk) && prompts.Asked.Count == askedThen + 3, "nor in a frame in another site's page");
    askedThen++;
    Check((await Get())["ok"] != null && prompts.Asked.Count == askedThen + 3, "and never without a pick");
    Check((await Get(pick: Pick(bobs with { CredentialId = [1, 2] })))["ok"] != null && (await Get(pick: Pick(bobs with { ItemId = pk.ItemId })))["ok"] != null && prompts.Asked.Count == askedThen + 5, "one that isn't there any more is asked about as any other");
    Check(By(await Get(pick: Pick(bobs), allow: [B64(pk.CredentialId)]), pk) && prompts.Asked.Count == askedThen + 6, "nor does a pick get past the site's allow list");
    Check(Err(await Get("https://evil.example/", pick: Pick(pk))) == "refused" && Err(await Get("https://example.com/", "example.com", pick: Pick(pk))) == "none", "or to another site");
    Check((await Create("erin"))["ok"] != null && prompts.Asked.Count == askedThen + 7, "and a new passkey always asks");
    m.Store.TrustsPickedPasskeys = false;

    // "Use the browser or a security key": not a no, so the browser asks, once it's in front.
    leftBefore = prompts.Left;
    prompts.Instead = true;
    Check(Err(await Get()) == "none" && Err(await Create("frank")) == "none" && prompts.Left == leftBefore + 2 && prompts.Behind == prompts.Left && !m.Core.PasskeysFor("webauthn.io").Any(k => k.UserName == "frank"), "asked for instead, the browser's own prompt answers, with the window out of the way first");
    prompts.Instead = false;

    // The page gives up: before it was asked, and while the prompt is up. A retry waits for the first to close.
    askedThen = prompts.Asked.Count;
    Ask(new { action = "passkeyCancel", request = "early", client = edge });
    Check(Err(await Get(request: "early")) == "not_allowed" && prompts.Asked.Count == askedThen, "a request whose cancel came first asks nothing");
    prompts.Hold = true;
    Clients.Wait = TimeSpan.FromSeconds(30); // the held one outlasts the checks here, on a busy machine too
    var promptedThen = prompts.Verified.Count;
    var open = Create("dave", request: "held");
    // Up before the next one asks: no window's thread puts the two in order here, as it does in the app.
    await Until(() => prompts.Verified.Count > promptedThen, "a new passkey's prompt comes up");
    Check(Err(await Get()) == "not_allowed", "one request at a time");
    _ = clients.Answer(JsonSerializer.SerializeToNode(new { action = "passkeyCancel", request = "held", client = edge }));
    Check(Err(await open) == "not_allowed" && !m.Core.PasskeysFor("webauthn.io").Any(k => k.UserName == "dave"), "given up on, its prompt closes and nothing is saved");
    prompts.Hold = false;
    Clients.Wait = TimeSpan.FromSeconds(2);
    Check((await Get())["ok"] != null, "and the next one is answered");

    // Locked: only a click on the page brings the window up.
    m.Lock();
    var up = prompts.Shown;
    Check(Err(await Get()) == "locked" && prompts.Shown == up && !Ask(new { action = "passkeyAvailable", client = edge })["ok"]!.GetValue<bool>(), "locked, a page that asks as it loads doesn't bring the window up");
    var waiting = Get(active: true);
    await m.UnlockWithHello();
    Check((await waiting)["ok"] != null && prompts.Shown == up + 1 && !prompts.Verified[^1], "a click does; unlocked there, it asks without Windows Hello a second time");
    m.Lock();
    waiting = Get(active: true);
    await Task.Delay(300);
    prompts.InSight = false;
    Check(Err(await waiting) == "locked", "with the window closed or minimized instead, the browser's own prompt answers");
    prompts.InSight = true;
    Check(Err(await Get(active: true)) == "locked", "and so it does when nobody unlocks it");
    var (keptThen, leftThen) = (prompts.Kept, prompts.Left);
    waiting = Get(active: true, request: "typing");
    await Task.Delay(300);
    Ask(new { action = "passkeyCancel", request = "typing", client = edge });
    Check(Err(await waiting) == "locked" && prompts.Kept == keptThen + 1 && prompts.Left == leftThen, "the page giving up meanwhile leaves the window up: the rest of a password being typed doesn't go to the page");
    Clients.Wait = TimeSpan.FromSeconds(30);
    var aside = prompts.Aside;
    unlocking = clients.Answer(JsonSerializer.SerializeToNode(new { action = "unlock", client = edge }));
    prompts.Hold = true;
    waiting = Get(active: true, request: "both");
    await m.UnlockWithHello();
    Check((await unlocking)["ok"] != null && prompts.Aside == aside, "the browser's Unlock leaves the window to a passkey that waits for it too");
    await Task.Delay(300);
    prompts.Hold = false;
    Ask(new { action = "passkeyCancel", request = "both", client = edge });
    Check(Err(await waiting) == "not_allowed" && prompts.Aside == aside + 1, "which steps aside once it's over");
    Clients.Wait = TimeSpan.FromSeconds(2);
    m.Lock();
    await m.UnlockWithHello();
    prompts.During = m.Lock;
    Check(Err(await Get()) == "not_allowed", "locking while the prompt is up hands nothing over");
    prompts.During = null;
    await m.UnlockWithHello();
    prompts.During = () => clients.Remove(edge.id);
    Check(Err(await Get()) == "unpaired", "nor does removing the browser meanwhile");
    prompts.During = null;
    prompts.AnswersPasskeys = false;
    Clients.Wait = TimeSpan.FromSeconds(1);
}

// Passkeys on the item: listed, and deleted from every device.
var itemKeys = m.Core.ItemPasskeys(pk.AccountId, pk.VaultId, pk.ItemId);
Check(itemKeys.Passkeys.Any(p => p.RpId == "webauthn.io" && p.UserName == "alice" && p.CredentialId.SequenceEqual(pk.CredentialId)) && itemKeys.Unreadable == 0, "the item lists its passkey");
m.RemovePasskey(new ItemRef(pk.AccountId, pk.VaultId, pk.ItemId), pk.CredentialId);
await Until(() => m.Core.ItemPasskeys(pk.AccountId, pk.VaultId, pk.ItemId).Passkeys.Length == 0 && m.Toast?.Message == "Passkey deleted", "deleting the passkey takes it off the item");
Check(!m.Core.PasskeysFor("webauthn.io").Any(p => p.CredentialId.SequenceEqual(pk.CredentialId)), "and the site no longer gets it");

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
Check(!s3.HideFromCapture && s3.AutoLockMinutes == 5 && s3.ClipboardSeconds == 90 && s3.SiteIcons, "settings read back from the file, with defaults for the rest");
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
var firstShared = await m.Call(c => c.CreateVault(acct, "Welcome"));
var invite = await m.Call(c => c.AddByLink(acct, false, null, [new VaultPick(firstShared, Role.Reader)]));
var mb = new Model(Path.Combine(dir, "bob"), "bob's PC", new FakeProtector(), new FakeHello(), new FakeClipboard());
// ----- Share links -----
var linkParts = (await m.Call(c => c.ShareParts(acct, vault, id))).Where(p => p.Id == "username").Select(p => p.Id).ToArray();
var shareUrl = await m.Call(c => c.CreateLink(acct, vault, id, linkParts, "", 3_600, true));
var madeLink = (await m.Call(c => c.Links(acct))).Single();
Check(madeLink.Url == shareUrl && Model.LinkText(madeLink) is (var linkTitle, "Shows Username", var until) && linkTitle == madeLink.Title && until.EndsWith(" · 1 view left"), "a share link is listed with its title, what it shows and its views");
await m.Call(c => c.DeleteLink(acct, madeLink.Id));
Check((await m.Call(c => c.Links(acct))).Length == 0, "and gone once deleted");
var bs = await mb.AddAccount(c => c.Signup(server, "bob", "a long password for bob", invite), r => (r.Account, r.SecretKey, r.Unlock));
Check(await mb.Added(bs.Account, bs.Unlock, bs.SecretKey, useHello: false), "bob signs up with alex's invite");
var bob = bs.Account.Id;
var bobCode = await mb.Call(c => c.MyVerifyCode(bob));
await m.Call(c => c.Sync(acct)); // picks up the invite's proof
Check((await m.Call(c => c.PeoplePage(acct))) is { Admin: true, Link: true } peopled && peopled.People.Single(p => p.Username == "bob") is { Group: PersonGroup.Other, Verified: true } bobRow
    && bobRow.Vaults.Single(v => v.Id == firstShared) is { Role: Role.Reader, Manage: true } && Text.Person(bobRow, false) == "1 vault" && Text.Person(bobRow, true) == "", "bob is on the People page, in the vault his invite carried");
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
// A change bob made offline, then alex let him only read the vault: the banner offers to review it, and dropping it
// brings the vault back as the server has it (as the ffi's unsendable_changes test does it).
var bl = await mb.Call(c => c.Login(server, bs.SecretKey, "a long password for bob"));
mb.Core.Lock(false);
mb.Core.Resume("http://127.0.0.1:9", bl.Unlock!);
mb.Core.PutItem(bob, family, null, Ffi.ItemTemplate("login") with { Title = "Bank" });
mb.Core.Lock(false);
await m.Call(c => c.ShareVault(acct, family, "bob", Role.Reader, null));
await mb.Unlock(mb.KnownAccount(bob)!, "a long password for bob");
await Until(() => !mb.Syncing && mb.BannerVault() is (_, var v, true) && v == family, "a change to a vault bob may only read now is offered for review on the banner");
var unsent = await mb.UnsentChanges(bob, family);
Check(unsent is { Name: "Family", Unlisted: false } && unsent.Changed.SequenceEqual(["Bank"]) && Text.UnsentText(unsent).StartsWith("You can only read Family now") && Text.UnsentText(unsent).Contains("Added or edited: Bank"),
    "Review… lists what can't be sent");
mb.DiscardChanges(bob, family);
await Until(() => mb.Running.Count == 0 && mb.Toast?.Message == "Dropped 1 unsent change", "Drop changes drops it");
Check(mb.BannerVault() == null && mb.Account(bob)!.ProblemUnsent.All(x => x == null) && mb.Core.Items(bob, family, "Bank", false).Length == 0, "and its warning, and the vault is as the server has it");
Check(await mb.UnsentChanges(bob, family) == null, "with nothing left to review");
await m.Call(c => c.Revoke(acct, family, "bob"));
Check((await m.Call(c => c.Members(acct, family))).All(x => x.Username != "bob"), "removing bob takes him off the vault");
var ci = await m.Call(c => c.CreateVault(acct, "CI"));
m.Reload();
var useAdd = new AgentPolicy(AgentContents.Use, AgentChanges.Add, ["deploy"], true, false);
var newAgent = await m.Call(c => c.CreateAgentWith(acct, "deploy-bot", [new VaultGrant(family, Model.StartPolicy), new VaultGrant(ci, useAdd)], Model.ExpiresAt(604_800)));
Check(newAgent.Key.StartsWith("ptk_") && newAgent.Warning == null, "a new agent's key, shown once");
var agents = await m.Call(c => c.Agents(acct));
var famAccess = agents[0].Access.Single(x => x.VaultId == family);
var ciAccess = agents[0].Access.Single(x => x.VaultId == ci);
Check(agents.Length == 1 && agents[0].Name == "deploy-bot" && !agents[0].Disabled && agents[0].Access.Length == 2 && famAccess.Expires > 0
    && Model.Same(famAccess.Policy, Model.StartPolicy) && Model.Same(ciAccess.Policy, useAdd) && !Model.Same(ciAccess.Policy, useAdd with { Tags = ["prod"] }),
    "New agent gives each ticked vault its own access, with the expiry");
Check(Text.Policy(ciAccess.Policy, null, false) == "Uses without seeing · adds items · tagged deploy · asks you first"
    && Text.Policy(ciAccess.Policy, null, true).Contains("\nOnly items tagged deploy")
    && Text.PolicyRest(new AgentPolicy(AgentContents.See, AgentChanges.Delete, [], false, true), null, false) == " · edits and deletes",
    "an access in words, as agent_policy_summary says it (comparing only with names only)");
Check(Text.Policy(ciAccess.Policy, null, false) == "U" + Ffi.AgentPolicySummary(ciAccess.Policy)[1..], "the same words as the core's");
Check(Model.TypedTags(" ci, ,prod ").SequenceEqual(["ci", "prod"]), "tags as typed");
var names = new AgentPolicy(AgentContents.Names, AgentChanges.None, [], false, true);
await m.Call(c => c.SetAgentAccess(acct, ci, "deploy-bot", names, null));
ciAccess = (await m.Call(c => c.Agents(acct)))[0].Access.Single(x => x.VaultId == ci);
Check(Model.Same(ciAccess.Policy, names) && ciAccess.Expires == null && Text.Policy(names, null, false) == "Names only · no changes · compares values", "Change sets what it may do in one vault");
Check(Model.Activity(agents[0] with { Activity = [new AgentEvent(9, 1, "CI", "", "a"), new AgentEvent(7, 1, "CI", "", "b")], MoreActivity = true },
        [new AgentEvent(7, 1, "CI", "", "b"), new AgentEvent(5, 1, "CI", "", "c")], false) is var (evs, more) && evs.Select(e => e.Seq).SequenceEqual((ulong[])[9, 7, 5]) && !more,
    "Load more adds older events without repeats, and says when none are left");
Check(Model.Activity(agents[0] with { Activity = [], MoreActivity = false }, [], false).Events.Length == 0, "no activity yet");
Check(!(await m.Call(c => c.AgentActivity(acct, "deploy-bot", 1_000_000))).More, "Load more reads a page");
await m.Call(c => c.ClearAgentActivity(acct, "deploy-bot"));

// Ask me first: a session waiting is counted in the Inbox, notified once, and gone when answered.
Check((await m.Call(c => c.Approvals(acct))).Length == 0, "no session waits yet");
var notified = new List<string>();
m.NewApproval += x => notified.Add(x.Id);
var inboxBefore = m.InboxCount;
var ask = new AgentApproval("00ff", "deploy-bot", ci, "CI", 1, "4821");
m.SetApprovals(acct, [ask]);
m.SetApprovals(acct, [ask]);
Check(m.InboxCount == inboxBefore + 1 && notified.SequenceEqual(["00ff"]), "a waiting session counts in the Inbox's badge, and notifies once");
Check(!await m.AnswerApproval(acct, "00ff", true) && m.Approvals(acct).Length == 0 && m.InboxCount == inboxBefore, "one not waiting any more leaves the Inbox, and says so");
m.SetApprovals(acct, [ask]);
m.DropApproval(acct, "00ff", answered: true);
Check(m.Approvals(acct).Length == 0, "answered, it's gone at once");
m.SetApprovals(acct, [ask]);
Check(notified.Count == 3, "and one back again notifies again");
m.SetApprovals(acct, []);

// Remove agent: off, then out of each vault this account manages.
Check(await m.RemoveAgent(acct, "deploy-bot", false, [(family, "Family"), (ci, "CI"), ("00", "Gone")]) is ["Gone"], "Remove turns it off and takes it out of each vault, naming the one that failed");
var removed = (await m.Call(c => c.Agents(acct)))[0];
Check(removed.Disabled && removed.Access.Length == 0 && Model.Listed([removed]).Length == 0, "removed, it's gone from the list");
Check(Text.RoleName(Role.Owner) == "Can manage" && Text.RoleName(null) == "Access ended", "roles as the apps word them");

// ----- Teams: Remove against the server, then its steps against stand-ins -----
Check(await m.Call(c => c.PeoplePage(acct)) is { Teams: { Team: null, Invites.Length: 0 }, Seat: Seat.NoTeam }, "a server with teams offers Make a team");
await m.Call(c => c.CreateTeam(acct, "Fam", 2));
Check(await m.Call(c => c.PeoplePage(acct)) is { Teams.Team: { IsOwner: true, Name: "Fam", Asked: 2, Until: null }, Seat: Seat.Unpaid }, "a new team, not paid for yet");
var teamVault = await m.Call(c => c.CreateVault(acct, "Team"));
await m.Call(c => c.AddPerson(acct, "bob", false, null, [new VaultPick(teamVault, Role.Reader)]));
m.Reload();
var bobVaults = await m.Call(c => c.TeamVaults(acct, "bob"));
Check(bobVaults.ToHashSet().SetEquals([firstShared, teamVault]), "the vaults alex owns that list bob");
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
Check(Text.Seats(fam) == "3 seats paid for (4 asked for)" && Text.Seats(fam with { Seats = 1, Asked = 1 }) == "1 seat paid for" && Text.DayOr(ulong.MaxValue) == "a day this PC can't show", "a team's seats and how long it's paid");
var carol = new PersonRow("carol", PersonGroup.Team, false, false, null, true, false, new TeamMemberInfo("carol", 1798545600, null, false, false, false), [new PersonVault("v1", "Family", Role.Reader, null, true), new PersonVault("v2", "Work", null, null, true)]);
Check(Text.Person(carol, true) == "Admin · joined Dec 29, 2026 · never signed in · No seat" && Text.Person(carol, false) == "Admin · never signed in · No seat · 1 vault", "a member's line on their page, and in the list");
Check(Text.Person(carol with { Member = null, Admin = false, Group = PersonGroup.Invited, Vaults = [] }, true) == "Invited" && Text.Person(carol with { Username = "bot", IsAgent = true, Owner = "bob", Member = null, Admin = false, Disabled = true, Group = PersonGroup.Disabled }, true) == "Agent of bob · disabled",
    "someone invited, and an agent");

// ----- Security keys for signing in, and deleting the account -----
var kimInvite = await m.Call(c => c.AddByLink(acct, false, null, []));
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
    public Task<bool> Confirm(string message, CancellationToken ct = default) => Task.FromResult(!Refuse);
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
    public Task<bool> Ask(string message, string? detail) => Allow(detail == null ? message : $"{message} {detail}");
    public void Done() => Left++;
    public int Left;
    public void ShowUnlock() => Shown++;
    public void KeepShown() => Kept++;
    public int Kept;
    public void StepAside() => Aside++;
    public int Aside;
    public bool InSight { get; set; } = true;
    public bool AnswersPasskeys { get; set; }
    public List<bool> Verified = [];
    public List<string> Notes = [];
    /// <summary>A prompt left open until the page gives up.</summary>
    public bool Hold;
    async Task Held(CancellationToken ct) { if (Hold) try { await Task.Delay(-1, ct); } catch (OperationCanceledException) { } }
    public async Task<int> PickPasskey(string message, string detail, IReadOnlyList<PasskeyInfo> found, bool verify, CancellationToken ct) { Verified.Add(verify); await Held(ct); if (Instead) throw new BrowserInstead(); return await Allow($"{message} {detail}") ? found.Count - 1 : -1; }
    public async Task<PasskeyPlace?> PlacePasskey(WebauthnRequest r, string detail, bool verify, CancellationToken ct) { Verified.Add(verify); await Held(ct); if (Instead) throw new BrowserInstead(); return await Allow($"{r.UserName} on {r.RpId}: {detail}") ? Place!(r) : null; }
    public Func<WebauthnRequest, PasskeyPlace>? Place;
    /// <summary>The person chooses the browser or a security key.</summary>
    public bool Instead;
    public Task OutOfFront() { Behind = Left; return Task.CompletedTask; }
    /// <summary><see cref="Left"/> when the window was last waited for to be out of the way.</summary>
    public int Behind;
    public Task<bool> PasskeyExists(string message, string detail, CancellationToken ct) => Allow($"{message}. {detail}");
    public void Notify(string text) => Notes.Add(text);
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
