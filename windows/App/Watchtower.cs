using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Watchtower: a count per finding, the opt-in breach check, and a list per finding. "Change" keeps a new password in
/// the item's history, then opens the editor with it and the site; "Merge…" makes one item of copies. What needn't be
/// fixed can be dismissed, and waits in a Dismissed group at the end, with Show again.
/// </summary>
static class WatchtowerPage
{
    public static UIElement Build(Model model, HomeScreen home)
    {
        List<WatchItem> With(Finding f) => [.. model.Watch.Where(w => w.Findings.Contains(f))];
        var breachOn = model.Store.BreachCheck;
        var breachKnown = breachOn && !model.BreachChecking && model.BreachChecked;
        var breached = model.Core.Items(null, null, "", false)
            .Where(s => model.Breached.ContainsKey(new ItemRef(s.AccountId, s.VaultId, s.Id).Key))
            .Select(s => new Line(new ItemRef(s.AccountId, s.VaultId, s.Id), s.Title, Lf("Seen in {n} breaches", ("n", model.Breached[new ItemRef(s.AccountId, s.VaultId, s.Id).Key]))))
            .ToList();

        var col = Col(12, Title(L("Watchtower"), 26));
        var counts = new (string, int?)[]
        {
            (L("Breached"), breachKnown ? breached.Count : null), (L("Breached sites"), breachOn && !model.BreachChecking && model.SitesKnown ? With(Finding.BreachedSite).Count : null),
            (L("Weak"), With(Finding.Weak).Count), (L("Reused"), With(Finding.Reused).Count), (L("Unsecured"), With(Finding.Unsecured).Count),
            (L("Expiring"), With(Finding.Expiring).Count), (L("Duplicates"), With(Finding.Duplicate).Count),
            (L("No 2FA"), With(Finding.NoTwoFactor).Count), (L("No passkey"), With(Finding.PasskeyAvailable).Count),
        };
        // Tiles share one width: 120, or wider when a label ("Mehrfach verwendet") needs it, so none wraps out of its tile.
        var widest = counts.Max(c => Muted(c.Item1, 12).Also(t => t.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity))).DesiredSize.Width);
        var stats = new VariableSizedWrapGrid { Orientation = Orientation.Horizontal, ItemWidth = Math.Max(120, Math.Ceiling(widest) + 28), ItemHeight = 76 };
        foreach (var (label, n) in counts)
        {
            var stat = Card(Col(0, T(n?.ToString() ?? "–", 24, n > 0 ? P.Warn : P.Fg, semibold: true).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center),
                Muted(label, 12).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center)).Also(c => c.VerticalAlignment = VerticalAlignment.Center), 8);
            stat.Margin = new Thickness(0, 0, 8, 8);
            AutomationProperties.SetName(stat, n is int count ? Lf("{label}: {count}", ("label", label), ("count", count)) : Lf("{label}: not checked", ("label", label)));
            stats.Children.Add(stat);
        }
        col.Children.Add(stats);

        var toggle = new ToggleSwitch { IsOn = breachOn, OnContent = "", OffContent = "", MinWidth = 0 };
        AutomationProperties.SetName(toggle, L("Check for breached passwords and sites"));
        toggle.Toggled += (_, _) => { if (toggle.IsOn != model.Store.BreachCheck) model.SetBreachCheck(toggle.IsOn); };
        var breachCard = Col(6, Spread(T(L("Check for breached passwords and sites")).Also(t => t.VerticalAlignment = VerticalAlignment.Center), toggle));
        if (model.BreachChecking) breachCard.Children.Add(Working(L("Checking…")));
        if (breachOn && !model.BreachChecking && model.BreachError != null)
        {
            breachCard.Children.Add(ErrorNote(model.BreachError));
            breachCard.Children.Add(Link(L("Try again"), model.CheckBreaches).Also(l => l.HorizontalAlignment = HorizontalAlignment.Left));
        }
        breachCard.Children.Add(Muted(L("Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this PC, never the password."), 12));
        breachCard.Children.Add(Muted(L("It also downloads Have I Been Pwned’s list of breached sites and compares it with your items here, so nobody learns which sites you use."), 12));
        col.Children.Add(Card(breachCard, 14));

        List<Line> Lines(Finding f) => [.. With(f).Select(w => new Line(new ItemRef(w.AccountId, w.VaultId, w.Id), w.Title, f switch
        {
            Finding.Reused => Lf("Used in {n} other items", ("n", w.ReusedWith)),
            Finding.BreachedSite => $"{w.Breach} · {Text.Day(w.BreachDay)}",
            Finding.Expiring => w.Expired ? Lf("Expired {date}", ("date", Text.Day(w.Expires))) : Lf("Expires {date}", ("date", Text.Day(w.Expires))),
            _ => w.Subtitle,
        }, f))];
        void Group(string title, IEnumerable<UIElement> rows)
        {
            var list = rows.ToList();
            if (list.Count == 0) return;
            col.Children.Add(Label(title).Also(l => l.Margin = new Thickness(0, 8, 0, 0)));
            foreach (var r in list) col.Children.Add(r);
        }
        void Found(Finding f, Act act) => Group(Name(f), Lines(f).Select(l => ItemRow(model, home, l, act)));

        Group(L("Breached"), breached.Select(l => ItemRow(model, home, l, Act.Change)));
        Found(Finding.BreachedSite, Act.Change | Act.Dismiss);
        Found(Finding.Weak, Act.Change);
        Found(Finding.Reused, Act.Change);
        Found(Finding.Unsecured, Act.None);
        Found(Finding.Expiring, Act.Dismiss);
        Group(Name(Finding.Duplicate), model.Duplicates.Select(g => Copies(model, home, g)));
        Found(Finding.NoTwoFactor, Act.Dismiss);
        Found(Finding.PasskeyAvailable, Act.Dismiss);
        Group(L("Dismissed"), model.Dismissed.SelectMany(w => w.Findings.Select(f => ItemRow(model, home, new Line(new ItemRef(w.AccountId, w.VaultId, w.Id), w.Title, Name(f), f), Act.ShowAgain))));
        if (model.Watch.Length == 0 && breached.Count == 0 && (!breachOn || (breachKnown && model.BreachError == null)))
            col.Children.Add(Row(8, Glyph("", 18, P.Accent), T(L("Nothing to fix. Nice."), 14, P.Accent)).Also(r => r.Margin = new Thickness(0, 16, 0, 0)));
        // Whose lists it goes by, as their licence (CC BY 4.0) asks.
        col.Children.Add(Col(0, Muted(L("The lists of breached sites and of sites that take passkeys come from Have I Been Pwned and 2factorauth (CC BY 4.0)."), 12),
            Row(12, new HyperlinkButton { Content = "haveibeenpwned.com", NavigateUri = new Uri("https://haveibeenpwned.com"), FontSize = 12, Padding = new Thickness(0, 4, 0, 4) },
                new HyperlinkButton { Content = "passkeys.2fa.directory", NavigateUri = new Uri("https://passkeys.2fa.directory"), FontSize = 12, Padding = new Thickness(0, 4, 0, 4) })).Also(c => c.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, L("Watchtower"));
        return Ui.Page(col, 760);
    }

    /// <summary>A row's buttons: Change the password, Dismiss the finding or Show it again, or none.</summary>
    [Flags]
    enum Act { None = 0, Change = 1, Dismiss = 2, ShowAgain = 4 }

    /// <summary>A row: the item, why it's listed, and the finding its Dismiss is about.</summary>
    record Line(ItemRef Item, string Title, string Why, Finding? Finding = null);

    /// <summary>A finding, as Watchtower's lists name it.</summary>
    static string Name(Finding f) => f switch
    {
        Finding.BreachedSite => L("Breached sites"),
        Finding.Weak => L("Weak passwords"),
        Finding.Reused => L("Reused passwords"),
        Finding.Unsecured => L("Unsecured websites"),
        Finding.Expiring => L("Expired or expiring soon"),
        Finding.Duplicate => L("Duplicates"),
        Finding.NoTwoFactor => L("Two-factor available"),
        _ => L("Passkey available"),
    };

    static Button RowButton(string text, string name, Action onClick, bool enabled = true) => Secondary(text, onClick, enabled: enabled).Also(b =>
    {
        b.HorizontalAlignment = HorizontalAlignment.Right;
        b.MinWidth = 88;
        b.VerticalAlignment = VerticalAlignment.Center;
        AutomationProperties.SetName(b, name);
        ToolTipService.SetToolTip(b, name);
    });

    static Button Opens(HomeScreen home, ItemRef r, string title, string sub)
    {
        var open = new Button
        {
            Content = Row(12, Monogram(title, 34), Col(0, T(Text.Untitled(title), 14, wrap: false), sub.Length > 0 ? Muted(sub, 12).Also(t => t.TextWrapping = TextWrapping.NoWrap) : null).Also(c => c.VerticalAlignment = VerticalAlignment.Center)),
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Left,
            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent),
            BorderThickness = new Thickness(0),
            Padding = new Thickness(4, 6, 4, 6),
        };
        AutomationProperties.SetName(open, Text.Untitled(title) + (sub.Length > 0 ? ", " + sub : ""));
        open.Click += (_, _) => home.Open(r);
        return open;
    }

    static UIElement ItemRow(Model model, HomeScreen home, Line w, Act act)
    {
        var r = w.Item;
        var title = ("title", (object)Text.Untitled(w.Title));
        if (!model.CanWrite(r.Account, r.Vault)) act = Act.None;
        var change = act.HasFlag(Act.Change)
            ? RowButton(L("Change"), Lf("Change the password of {title}", title), () => model.ChangePassword(r, data =>
            {
                home.Edit(r, data);
                if (data.Urls.FirstOrDefault() is string url) _ = ItemDetail.OpenUrl(url);
            }))
            : null;
        var again = act.HasFlag(Act.ShowAgain);
        var dismiss = w.Finding is Finding f && (again || act.HasFlag(Act.Dismiss))
            ? RowButton(again ? L("Show again") : L("Dismiss"), (f == Finding.NoTwoFactor, again) switch
            {
                (true, false) => Lf("Stop suggesting two-factor for {title}", title),
                (true, true) => Lf("Suggest two-factor for {title} again", title),
                (false, false) => Lf("Dismiss this for {title}", title),
                (false, true) => Lf("Show this for {title} again", title),
            }, () => model.Dismiss(f, r, w.Title, !again), enabled: !model.Running.Contains("dismiss/" + r.Key))
            : null;
        return Card(Spread(Opens(home, r, w.Title, w.Why), change, dismiss), 4);
    }

    /// <summary>One of a group of copies: what it is and when it changed.</summary>
    static string CopyText(ItemSummary s)
    {
        var changed = Lf("Changed {date}", ("date", Text.Day(s.Updated / 1000)));
        return s.Subtitle.Length > 0 ? $"{s.Subtitle} · {changed}" : changed;
    }

    /// <summary>A group of copies, with Merge… and Dismiss for all of it.</summary>
    static UIElement Copies(Model model, HomeScreen home, DuplicateGroup g)
    {
        var col = Col(0);
        foreach (var s in g.Items) col.Children.Add(Opens(home, new ItemRef(s.AccountId, s.VaultId, s.Id), s.Title, CopyText(s)));
        if (model.CanWrite(g.AccountId, g.VaultId))
        {
            var first = g.Items[0];
            var r = new ItemRef(first.AccountId, first.VaultId, first.Id);
            var title = ("title", (object)Text.Untitled(first.Title));
            var busy = model.Running.Contains("dismiss/" + r.Key) || model.Running.Contains(Model.Merging);
            var merge = RowButton(L("Merge…"), Lf("Merge the copies of {title}", title), () => Dialogs.Run(model, () => Dialogs.Merge(model, col.XamlRoot, g.Items.Select(i => new ItemRef(i.AccountId, i.VaultId, i.Id)).ToArray())), !busy);
            var dismiss = RowButton(L("Dismiss"), Lf("Dismiss this for {title}", title), () => model.Dismiss(Finding.Duplicate, r, first.Title, true, [.. g.Items.Select(i => i.Id)]), !busy);
            col.Children.Add(Row(8, dismiss, g.Items.DistinctBy(i => i.Kind).Count() == 1 ? merge : null).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Right; b.Margin = new Thickness(0, 4, 0, 4); }));
        }
        return Card(col, 4);
    }
}
