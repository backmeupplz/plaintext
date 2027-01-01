using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>
/// Watchtower: a count per finding, which goes to its list, the opt-in breach check, and a list per finding. "Change"
/// keeps a new password in the item's history, then opens the editor with it and the site; "Merge…" makes one item of
/// copies. What needn't be fixed can be dismissed, and waits in a Dismissed group at the end, with Show again.
/// </summary>
static class WatchtowerPage
{
    /// <summary>The page, gone to a list, or scrolled back to where it was (<see cref="At"/>).</summary>
    public static ScrollViewer Build(Model model, HomeScreen home, Place? at)
    {
        var lists = new Lists();
        List<WatchItem> With(Finding f) => [.. model.Watch.Where(w => w.Findings.Contains(f))];
        var breachOn = model.Store.BreachCheck;
        var breachKnown = breachOn && !model.BreachChecking && model.BreachChecked;
        var breached = model.Core.Items(null, null, "", false)
            .Where(s => model.Breached.ContainsKey(new ItemRef(s.AccountId, s.VaultId, s.Id).Key))
            .Select(s => new Line(new ItemRef(s.AccountId, s.VaultId, s.Id), s.Title, Lf("Seen in {n} breaches", ("n", model.Breached[new ItemRef(s.AccountId, s.VaultId, s.Id).Key]))))
            .ToList();

        var col = Col(12, Title(L("Watchtower"), 26));
        var counts = new (string, int?, string List)[]
        {
            (L("Breached"), breachKnown ? breached.Count : null, L("Breached")),
            (L("Breached sites"), breachOn && !model.BreachChecking && model.SitesKnown ? With(Finding.BreachedSite).Count : null, Name(Finding.BreachedSite)),
            (L("Weak"), With(Finding.Weak).Count, Name(Finding.Weak)), (L("Reused"), With(Finding.Reused).Count, Name(Finding.Reused)),
            (L("Unsecured"), With(Finding.Unsecured).Count, Name(Finding.Unsecured)), (L("Expiring"), With(Finding.Expiring).Count, Name(Finding.Expiring)),
            (L("Duplicates"), With(Finding.Duplicate).Count, Name(Finding.Duplicate)), (L("No 2FA"), With(Finding.NoTwoFactor).Count, Name(Finding.NoTwoFactor)),
            (L("No passkey"), With(Finding.PasskeyAvailable).Count, Name(Finding.PasskeyAvailable)),
        };
        // Tiles share one width: 120, or wider when a label ("Mehrfach verwendet") needs it, so none wraps out of its tile.
        var widest = counts.Max(c => Muted(c.Item1, 12).Also(t => t.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity))).DesiredSize.Width);
        var stats = new VariableSizedWrapGrid { Orientation = Orientation.Horizontal, ItemWidth = Math.Max(120, Math.Ceiling(widest) + 28), ItemHeight = 76 };
        ScrollViewer page = null!;
        foreach (var (label, n, list) in counts)
        {
            var face = Col(0, T(n?.ToString() ?? "–", 24, n > 0 ? P.Warn : P.Fg, semibold: true).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center),
                Muted(label, 12).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center)).Also(c => c.VerticalAlignment = VerticalAlignment.Center);
            // With something in its list, a button that goes there, looking like the card.
            FrameworkElement stat = !(n > 0) ? Card(face, 8) : new Button
            {
                Content = face,
                Background = P.Surface,
                BorderBrush = P.Line,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(8),
                HorizontalAlignment = HorizontalAlignment.Stretch,
                VerticalAlignment = VerticalAlignment.Stretch,
            }.Also(b => b.Click += (_, _) => GoTo(page, new Place(list), Animations));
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
            Finding.BreachedSite => $"{w.Breach} · {Text.Day(w.BreachDay)}",
            Finding.Expiring => w.Expired ? Lf("Expired {date}", ("date", Text.Day(w.Expires))) : Lf("Expires {date}", ("date", Text.Day(w.Expires))),
            _ => w.Subtitle,
        }, f))];
        void Found(Finding f, Act act) => lists.Add(Name(f), Lines(f).Select(l => ItemRow(model, home, l, act)));

        lists.Add(L("Breached"), breached.Select(l => ItemRow(model, home, l, Act.Change)));
        Found(Finding.BreachedSite, Act.Change | Act.Dismiss);
        Found(Finding.Weak, Act.Change);
        lists.Add(Name(Finding.Reused), model.Reused.Select(g => Reused(model, home, g)));
        Found(Finding.Unsecured, Act.None);
        Found(Finding.Expiring, Act.Dismiss);
        lists.Add(Name(Finding.Duplicate), model.Duplicates.Select(g => Copies(model, home, g)));
        Found(Finding.NoTwoFactor, Act.Dismiss);
        Found(Finding.PasskeyAvailable, Act.Dismiss);
        lists.Add(L("Dismissed"), model.Dismissed.SelectMany(w => w.Findings.Select(f => ItemRow(model, home, new Line(new ItemRef(w.AccountId, w.VaultId, w.Id), w.Title, Name(f), f), Act.ShowAgain))));
        if (lists.Any) col.Children.Add(lists.View);
        if (model.Watch.Length == 0 && breached.Count == 0 && (!breachOn || (breachKnown && model.BreachError == null)))
            col.Children.Add(Row(8, Glyph("", 18, P.Accent), T(L("Nothing to fix. Nice."), 14, P.Accent)).Also(r => r.Margin = new Thickness(0, 16, 0, 0)));
        // Whose lists it goes by, as their licence (CC BY 4.0) asks.
        col.Children.Add(Col(0, Muted(L("The lists of breached sites and of sites that take passkeys come from Have I Been Pwned and 2factorauth (CC BY 4.0)."), 12),
            Row(12, new HyperlinkButton { Content = "haveibeenpwned.com", NavigateUri = new Uri("https://haveibeenpwned.com"), FontSize = 12, Padding = new Thickness(0, 4, 0, 4) },
                new HyperlinkButton { Content = "passkeys.2fa.directory", NavigateUri = new Uri("https://passkeys.2fa.directory"), FontSize = 12, Padding = new Thickness(0, 4, 0, 4) })).Also(c => c.Margin = new Thickness(0, 16, 0, 0)));
        col.Children.Add(new Border { Height = 24 });
        AutomationProperties.SetName(col, L("Watchtower"));
        page = Ui.Page(col, 760);
        page.Tag = lists;
        if (at != null) page.Loaded += (_, _) => GoTo(page, at);
        return page;
    }

    /// <summary>A place on the page: a list, and how far past that row of it (its heading is 0) the page's top is, or null to only go to the list, with the keyboard.</summary>
    public record Place(string List, int Row = 0, double? Past = null);

    /// <summary>What a row of the lists is, which its height goes by.</summary>
    enum Part { Heading, Item, Note, Buttons }

    /// <summary>
    /// The lists' headings and rows, one under another, made only around what's in sight: a vault can have thousands of
    /// findings. A card of several rows is as many pieces here, so one of any length stays cheap. It's the layout too:
    /// StackLayout guesses the heights of rows it hasn't made, and could show nothing after a long jump.
    /// </summary>
    sealed partial class Lists : VirtualizingLayout, IElementFactory
    {
        readonly List<(Func<UIElement> Make, (Part, bool Top, bool End) Shape)> rows = [];
        readonly List<(string Name, int Row)> headings = [];
        readonly Stack<Border> free = new();
        ItemsRepeater? view;
        /// <summary>Where each row begins, and the last ends.</summary>
        double[] tops = [];
        double width = -1;
        /// <summary>The rows in the page now.</summary>
        int from, to;

        public bool Any => rows.Count > 0;

        public ItemsRepeater View => view ??= new ItemsRepeater
        {
            Layout = this,
            ItemTemplate = this,
            ItemsSource = Enumerable.Range(0, rows.Count).ToList(),
            Margin = new Thickness(0, 0, 0, -12), // the space after the last row is the page's own
            TabFocusNavigation = KeyboardNavigationMode.Local, // every row's buttons; the lists are one stop otherwise
        };

        public void Add(string title, IEnumerable<(Part, Func<UIElement>)[]> cards)
        {
            var heading = rows.Count;
            rows.Add((() => Label(title).Also(l => l.Margin = new Thickness(0, 8, 0, 12)), (Part.Heading, true, true)));
            foreach (var card in cards)
                for (var i = 0; i < card.Length; i++)
                {
                    var (part, make) = card[i];
                    var (top, end) = (i == 0, i == card.Length - 1);
                    rows.Add((() => Card(make()).Also(c =>
                    {
                        var (t, e) = (top ? 1 : 0, end ? 1 : 0);
                        c.BorderThickness = new Thickness(1, t, 1, e);
                        c.CornerRadius = new CornerRadius(12 * t, 12 * t, 12 * e, 12 * e);
                        c.Padding = new Thickness(4, 4 * t, 4, 4 * e);
                        c.Margin = new Thickness(0, 0, 0, 12 * e);
                    }), (part, top, end)));
                }
            if (rows.Count == heading + 1) rows.RemoveAt(heading); else headings.Add((title, heading));
        }

        /// <summary>Where a place is among the rows: its list may have got shorter. Null when the list is gone.</summary>
        public int? Row(Place p)
        {
            var i = headings.FindIndex(h => h.Name == p.List);
            return i < 0 ? null : Math.Min(headings[i].Row + p.Row, (i + 1 < headings.Count ? headings[i + 1].Row : rows.Count) - 1);
        }

        /// <summary>Laid out, so each row has its place.</summary>
        public bool Ready => tops.Length > 0;

        /// <summary>How far under the lists' top a row is.</summary>
        public double Top(int row) => tops[row];

        /// <summary>The place <paramref name="y"/> under the lists' top; a pixel short of a row, it's that row's.</summary>
        public Place At(double y)
        {
            var row = RowAt(y + 1);
            var (name, heading) = headings.Last(h => h.Row <= row);
            return new Place(name, row - heading, y - tops[row]);
        }

        int RowAt(double y)
        {
            var i = Array.BinarySearch(tops, 0, rows.Count, y);
            return i >= 0 ? i : Math.Max(0, ~i - 1);
        }

        protected override Windows.Foundation.Size MeasureOverride(VirtualizingLayoutContext context, Windows.Foundation.Size available)
        {
            var room = new Windows.Foundation.Size(available.Width, double.PositiveInfinity);
            double Height(int row)
            {
                var e = context.GetOrCreateElementAt(row);
                e.Measure(room);
                return e.DesiredSize.Height;
            }
            if (available.Width != width)
            {
                width = available.Width;
                // Rows of one shape are as high as its first.
                var heights = new Dictionary<(Part, bool, bool), double>();
                tops = new double[rows.Count + 1];
                for (var i = 0; i < rows.Count; i++)
                {
                    if (!heights.TryGetValue(rows[i].Shape, out var h)) heights[rows[i].Shape] = h = Height(i);
                    tops[i + 1] = tops[i] + h;
                }
            }
            var near = context.RealizationRect;
            from = to = RowAt(near.Top);
            for (; to < rows.Count && tops[to] < near.Bottom; to++)
            {
                // But for one with no second line, a name in a taller script, a note that wraps.
                var more = Height(to) - (tops[to + 1] - tops[to]);
                if (Math.Abs(more) > 0.01) for (var i = to + 1; i < tops.Length; i++) tops[i] += more;
            }
            return new(available.Width, tops[^1]);
        }

        protected override Windows.Foundation.Size ArrangeOverride(VirtualizingLayoutContext context, Windows.Foundation.Size final)
        {
            for (var i = from; i < to; i++) context.GetOrCreateElementAt(i).Arrange(new(0, tops[i], final.Width, tops[i + 1] - tops[i]));
            return final;
        }

        public UIElement GetElement(ElementFactoryGetArgs args)
        {
            if (!free.TryPop(out var slot)) slot = new Border();
            slot.Child = rows[(int)args.Data].Make();
            return slot;
        }

        public void RecycleElement(ElementFactoryRecycleArgs args)
        {
            var slot = (Border)args.Element;
            slot.Child = null;
            free.Push(slot);
        }
    }

    /// <summary>Brings a list to the top of the page, and the keyboard to its first item; or, with how far past a row, only scrolls there.</summary>
    static void GoTo(ScrollViewer page, Place to, bool animate = false)
    {
        var lists = (Lists)page.Tag;
        if (!page.IsLoaded || lists.Row(to) is not int row) return; // drawn again meanwhile
        page.UpdateLayout();
        if (!lists.Ready) return;
        var y = Math.Min(Y(lists, page) + page.VerticalOffset + lists.Top(row) + (to.Past ?? 0), page.ScrollableHeight);
        if (Math.Abs(y - page.VerticalOffset) >= 1)
        {
            page.ViewChanged += There;
            page.ChangeView(null, y, null, !animate);
            return;
        }
        // A group begins with its note.
        for (var i = row + 1; to.Past == null && i <= row + 2; i++)
            if (lists.View.TryGetElement(i) is { } e && FocusManager.FindFirstFocusableElement(e) is Control first) { first.Focus(FocusState.Programmatic); return; }

        void There(object? sender, ScrollViewerViewChangedEventArgs e)
        {
            if (e.IsIntermediate) return;
            page.ViewChanged -= There;
            // Rows made on the way may be of other heights than thought, so once more, unless the person scrolled elsewhere.
            if (Math.Abs(Math.Min(y, page.ScrollableHeight) - page.VerticalOffset) < 1) page.DispatcherQueue.TryEnqueue(() => GoTo(page, to));
        }
    }

    /// <summary>Where a page is scrolled to, as <see cref="Build"/> takes it, or null before the lists.</summary>
    public static Place? At(ScrollViewer page) => (Lists)page.Tag is { Ready: true } lists && Y(lists, page) is < 1 and var y ? lists.At(-y) : null;

    /// <summary>How far under the page's top the lists are now.</summary>
    static double Y(Lists lists, ScrollViewer page) => lists.View.TransformToVisual(page).TransformPoint(new Windows.Foundation.Point(0, 0)).Y;

    /// <summary>A row's buttons: Change the password, Dismiss the finding or Show it again, or none.</summary>
    [Flags]
    enum Act { None = 0, Change = 1, Dismiss = 2, ShowAgain = 4 }

    /// <summary>A row: the item, why it's listed, and the finding its Dismiss is about.</summary>
    record Line(ItemRef Item, string Title, string Why, Finding? Finding = null);

    /// <summary>A finding, as Watchtower's lists name it.</summary>
    public static string Name(Finding f) => f switch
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

    /// <summary>A card of one row.</summary>
    static (Part, Func<UIElement>)[] ItemRow(Model model, HomeScreen home, Line w, Act act) => [(Part.Item, () => Buttons(model, home, w, act))];

    /// <summary>A row without its card: the item, and its buttons.</summary>
    static Grid Buttons(Model model, HomeScreen home, Line w, Act act)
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
        return Spread(Opens(home, r, w.Title, w.Why), change, dismiss);
    }

    /// <summary>The button that makes one item of <paramref name="items"/>, named for the first.</summary>
    static Button MergeButton(Model model, ItemSummary[] items, bool enabled)
    {
        Button b = null!;
        return b = RowButton(L("Merge…"), Lf("Merge the copies of {title}", ("title", Text.Untitled(items[0].Title))), () => Dialogs.Run(model, () => Dialogs.Merge(model, b.XamlRoot, items.Select(HomeScreen.Ref).ToArray())), enabled);
    }

    /// <summary>Items that share a password, each with Change, then Merge… for the ones among them that are one login saved more than once.</summary>
    static (Part, Func<UIElement>)[] Reused(Model model, HomeScreen home, ReusedGroup g) =>
    [
        (Part.Note, () => Muted(Lf("Same password in {n} items", ("n", g.Items.Length)), 12).Also(t => t.Margin = new Thickness(4, 4, 4, 2))),
        .. g.Items.SelectMany(s => ItemRow(model, home, new Line(HomeScreen.Ref(s), s.Title, home.WithVault(s)), Act.Change)),
        .. g.Same.Length > 1 && g.Same.All(s => model.CanWrite(s.AccountId, s.VaultId))
            ? ((Part, Func<UIElement>)[])[(Part.Buttons, () => MergeButton(model, g.Same, !model.Running.Contains(Model.Merging)).Also(b => b.Margin = new Thickness(0, 4, 0, 4)))]
            : [],
    ];

    /// <summary>One of a group of copies: what it is and when it changed.</summary>
    static string CopyText(ItemSummary s)
    {
        var changed = Lf("Changed {date}", ("date", Text.Day(s.Updated / 1000)));
        return s.Subtitle.Length > 0 ? $"{s.Subtitle} · {changed}" : changed;
    }

    /// <summary>A group of copies, with Merge… and Dismiss for all of it.</summary>
    static (Part, Func<UIElement>)[] Copies(Model model, HomeScreen home, DuplicateGroup g)
    {
        var opens = g.Items.Select(s => (Part.Item, (Func<UIElement>)(() => Opens(home, HomeScreen.Ref(s), s.Title, CopyText(s)))));
        if (!model.CanWrite(g.AccountId, g.VaultId)) return [.. opens];
        return [.. opens, (Part.Buttons, () =>
        {
            var first = g.Items[0];
            var r = HomeScreen.Ref(first);
            var title = ("title", (object)Text.Untitled(first.Title));
            var busy = model.Running.Contains("dismiss/" + r.Key) || model.Running.Contains(Model.Merging);
            var merge = MergeButton(model, g.Items, !busy);
            var dismiss = RowButton(L("Dismiss"), Lf("Dismiss this for {title}", title), () => model.Dismiss(Finding.Duplicate, r, first.Title, true, [.. g.Items.Select(i => i.Id)]), !busy);
            return Row(8, dismiss, g.Items.DistinctBy(i => i.Kind).Count() == 1 ? merge : null).Also(b => { b.HorizontalAlignment = HorizontalAlignment.Right; b.Margin = new Thickness(0, 4, 0, 4); });
        })];
    }
}
