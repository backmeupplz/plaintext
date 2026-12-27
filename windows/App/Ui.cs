using Microsoft.UI;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace Plaintext;

/// <summary>
/// UI.md's colors. One brush per color for the whole app: a light/dark switch recolors them in place, so the screens
/// (and whatever is typed in them) stay as they are.
/// </summary>
sealed class Palette
{
    public bool Dark { get; private set; }
    public readonly SolidColorBrush Bg = new(), Surface = new(), Code = new(), Line = new(), Fg = new(), Muted = new(),
        Accent = new(), AccentFg = new(), Warn = new(), Danger = new();

    public Palette(bool dark) => Set(dark);

    public void Set(bool dark)
    {
        Dark = dark;
        static Color C(uint rgb) => Color.FromArgb(255, (byte)(rgb >> 16), (byte)(rgb >> 8), (byte)rgb);
        Bg.Color = C(dark ? 0x111110u : 0xfbfbf8u);
        Surface.Color = C(dark ? 0x191917u : 0xf3f2ecu);
        Code.Color = C(dark ? 0x1d1d1bu : 0xefeee7u);
        Line.Color = C(dark ? 0x282825u : 0xe4e3dcu);
        Fg.Color = C(dark ? 0xecebe5u : 0x1b1b19u);
        Muted.Color = C(dark ? 0x9a9991u : 0x66665fu);
        Accent.Color = C(dark ? 0x4cc38au : 0x1f7a4du);
        AccentFg.Color = C(dark ? 0x0d1f16u : 0xffffffu);
        Warn.Color = C(dark ? 0xf0a060u : 0xb4561cu);
        Danger.Color = C(dark ? 0xf97066u : 0xb42318u);
    }
}

/// <summary>Small builders for the windows, which are made in code (like Compose on Android) rather than XAML.</summary>
static class Ui
{
    public static readonly Palette P = new(false);
    public static readonly FontFamily Mono = new("Cascadia Mono, Consolas");

    public static TextBlock T(string text, double size = 14, Brush? color = null, bool bold = false, bool semibold = false, bool mono = false, bool wrap = true)
    {
        var t = new TextBlock
        {
            Text = text,
            FontSize = size,
            Foreground = color ?? P.Fg,
            TextWrapping = wrap ? TextWrapping.Wrap : TextWrapping.NoWrap,
            TextTrimming = wrap ? TextTrimming.None : TextTrimming.CharacterEllipsis,
            IsTextSelectionEnabled = false,
        };
        if (bold) t.FontWeight = FontWeights.Bold;
        if (semibold) t.FontWeight = FontWeights.SemiBold;
        if (mono)
        {
            // Keys, codes and addresses read left to right in Arabic too, with Western digits, at the line's start. (Other
            // text finds its direction from its first letter; Lf isolates the values in an Arabic sentence, so that's Arabic.)
            t.FontFamily = Mono;
            t.FlowDirection = FlowDirection.LeftToRight;
            if (L10n.Rtl) { t.Language = "en-US"; t.TextAlignment = TextAlignment.Right; }
        }
        return t;
    }

    /// <summary>A window's content in the app's language: right to left in Arabic, and the language's own glyphs where
    /// they differ (Han characters in Japanese, Korean and Chinese). Arabic keeps Windows' own XAML language, since "ar"
    /// would write every number, a server's address included, in Arabic-Indic digits.</summary>
    public static void Localize(FrameworkElement e)
    {
        e.FlowDirection = L10n.Rtl ? FlowDirection.RightToLeft : FlowDirection.LeftToRight;
        if (L10n.Language is "ja" or "ko" or "zh-Hans" or "zh-Hant") e.Language = L10n.Language;
    }

    public static TextBlock Muted(string text, double size = 13) => T(text, size, P.Muted);
    public static TextBlock Label(string text) => T(text, 12, P.Muted, semibold: true);
    public static TextBlock Title(string text, double size = 28) => T(text, size, semibold: true);

    /// <summary>The wordmark: <c>plain</c> in fg and <c>text</c> in accent, monospace, bold.</summary>
    public static TextBlock Wordmark(double size)
    {
        var t = new TextBlock { FontFamily = Mono, FontSize = size, FontWeight = FontWeights.Bold, FlowDirection = FlowDirection.LeftToRight };
        t.Inlines.Add(new Microsoft.UI.Xaml.Documents.Run { Text = "plain", Foreground = P.Fg });
        t.Inlines.Add(new Microsoft.UI.Xaml.Documents.Run { Text = "text", Foreground = P.Accent });
        AutomationProperties.SetName(t, "Plaintext");
        return t;
    }

    public static StackPanel Col(double spacing, params UIElement?[] children)
    {
        var s = new StackPanel { Spacing = spacing };
        foreach (var c in children) if (c != null) s.Children.Add(c);
        return s;
    }

    public static StackPanel Row(double spacing, params UIElement?[] children)
    {
        var s = new StackPanel { Orientation = Orientation.Horizontal, Spacing = spacing };
        foreach (var c in children) if (c != null) s.Children.Add(c);
        return s;
    }

    /// <summary>A dialog in the app's language (<see cref="Localize"/>): dialogs sit over the window, so they don't take on its direction.</summary>
    public static T Localized<T>(this T e) where T : FrameworkElement { Localize(e); return e; }

    /// <summary>Buttons in a row that goes on to a new line when it runs out of room: a narrow window, or longer words.</summary>
    public static WrapPanel Wrap(double spacing, params UIElement?[] children)
    {
        var w = new WrapPanel { Spacing = spacing };
        foreach (var c in children) if (c != null) w.Children.Add(c);
        return w;
    }

    /// <summary>Content that stretches, followed by fixed-width content, in one row.</summary>
    public static Grid Spread(UIElement main, params UIElement?[] trailing)
    {
        var g = new Grid { ColumnSpacing = 4 };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        g.Children.Add(main);
        var i = 1;
        foreach (var t in trailing)
        {
            if (t == null) continue;
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Grid.SetColumn((FrameworkElement)t, i++);
            g.Children.Add(t);
        }
        return g;
    }

    public static Button Primary(string text, Action onClick, bool enabled = true)
    {
        var b = new Button
        {
            Content = text,
            Style = (Style)Application.Current.Resources["AccentButtonStyle"],
            HorizontalAlignment = HorizontalAlignment.Stretch,
            MinHeight = 40,
            IsEnabled = enabled,
            CornerRadius = new CornerRadius(8),
        };
        b.Click += (_, _) => onClick();
        return b;
    }

    public static Button Secondary(string text, Action onClick, bool enabled = true, Symbol? icon = null)
    {
        var b = new Button
        {
            Content = icon is Symbol s ? Row(8, new SymbolIcon(s), new TextBlock { Text = text }) : text,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Center,
            MinHeight = 40,
            IsEnabled = enabled,
            CornerRadius = new CornerRadius(8),
        };
        AutomationProperties.SetName(b, text);
        b.Click += (_, _) => onClick();
        return b;
    }

    /// <summary>The small *Send feedback* link under the first-run and unlock screens, where people get stuck.</summary>
    public static HyperlinkButton FeedbackLink(Model model) =>
        Link(L("Send feedback"), () => Feedback.Send(model)).Also(l => { l.HorizontalAlignment = HorizontalAlignment.Center; l.FontSize = 12; l.Foreground = P.Muted; });

    public static HyperlinkButton Link(string text, Action onClick)
    {
        var b = new HyperlinkButton { Content = text, HorizontalAlignment = HorizontalAlignment.Center };
        b.Click += (_, _) => onClick();
        return b;
    }

    /// <summary>A tap inside <paramref name="row"/> that landed on one of its buttons: the button's alone. Its source is
    /// whatever was drawn there (the glyph, deep in the button's template), and WinUI passes it on to the row too.</summary>
    public static bool OnButton(object source, DependencyObject row)
    {
        for (var o = source as DependencyObject; o != null && o != row; o = VisualTreeHelper.GetParent(o))
            if (o is Microsoft.UI.Xaml.Controls.Primitives.ButtonBase) return true;
        return false;
    }

    /// <summary>A borderless icon button whose name screen readers say.</summary>
    public static Button Icon(Symbol symbol, string name, Action onClick, Brush? color = null)
    {
        var b = new Button
        {
            Content = new SymbolIcon(symbol) { Foreground = color ?? P.Muted },
            Background = new SolidColorBrush(Colors.Transparent),
            BorderThickness = new Thickness(0),
            Padding = new Thickness(8),
            MinWidth = 40,
            MinHeight = 40,
        };
        AutomationProperties.SetName(b, name);
        ToolTipService.SetToolTip(b, name);
        b.Click += (_, _) => onClick();
        return b;
    }

    // ----- Loading (UI.md "Loading"): no spinners -----

    /// <summary>Windows' "Animation effects": off, the dots and bars stay still.</summary>
    public static bool Animations => new Windows.UI.ViewManagement.UISettings().AnimationsEnabled;

    /// <summary>Every dot row and stepped bar, stepped by one timer a few times a second (never every frame) until it's off screen.</summary>
    sealed class Ticking(FrameworkElement e) { public readonly WeakReference<FrameworkElement> E = new(e); public bool Shown; }
    static readonly List<Ticking> ticking = [];
    static DispatcherTimer? ticker;

    public static void Tick(FrameworkElement e)
    {
        if (!Animations) return;
        ticking.Add(new Ticking(e));
        if (ticker != null) return;
        ticker = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
        ticker.Tick += (_, _) =>
        {
            foreach (var t in ticking) if (t.E.TryGetTarget(out var x) && x.XamlRoot != null) { t.Shown = true; Step(x); }
            // Gone, or taken off screen after it showed (one not shown yet is waiting for its first layout).
            ticking.RemoveAll(t => !t.E.TryGetTarget(out var x) || (x.XamlRoot == null || x.Visibility == Visibility.Collapsed) && t.Shown);
            if (ticking.Count == 0) { ticker.Stop(); ticker = null; }
        };
        ticker.Start();
    }

    static void Step(FrameworkElement e)
    {
        // Which dot is lit comes from the clock, so a row drawn again carries on where the last one was.
        if (e is StackPanel dots)
        {
            var n = Environment.TickCount64 / 250 % 3;
            for (var i = 0; i < dots.Children.Count; i++) dots.Children[i].Opacity = i == n ? 1 : 0.35;
        }
        // A bar without a count fills a step at a time, slower as it goes.
        // Nothing for the first 200 ms, so a quick answer shows nothing.
        else if (e is ProgressBar { Tag: DateTime since } bar)
        {
            var t = (DateTime.UtcNow - since).TotalSeconds;
            bar.Value = 100 * (1 - 1 / (1 + t / 4));
            bar.Opacity = t < 0.2 ? 0 : 1;
        }
    }

    /// <summary>Three small dots that light up one after another, four steps a second.</summary>
    public static StackPanel Dots(Brush? color = null)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 3, VerticalAlignment = VerticalAlignment.Center };
        for (var i = 0; i < 3; i++) row.Children.Add(new Microsoft.UI.Xaml.Shapes.Ellipse { Width = 4, Height = 4, Fill = color ?? P.Muted, Opacity = i == 0 ? 1 : 0.35 });
        AutomationProperties.SetAccessibilityView(row, Microsoft.UI.Xaml.Automation.Peers.AccessibilityView.Raw);
        Step(row);
        Tick(row);
        return row;
    }

    /// <summary>What's being done (Checking…, Signing in…), with the three dots after it.</summary>
    public static StackPanel Working(string doing, double size = 13) => Row(6, Muted(doing, size), Dots());

    /// <summary>
    /// <paramref name="b"/> waits on work that began at <paramref name="since"/>: it takes no more clicks at once, looks the
    /// same for the first 150 ms, then keeps its size and color and says <paramref name="doing"/> (null: only the dots,
    /// for an icon button) with the dots after it.
    /// </summary>
    public static void Busy(Button b, string? doing, DateTime since)
    {
        if (busyButtons.TryGetValue(b, out _)) return;
        var was = new BusyWas(b.Content, b.MinWidth, b.MinHeight, b.IsTabStop);
        busyButtons.Add(b, was);
        b.IsHitTestVisible = false;
        b.IsTabStop = false;
        if (doing != null) AutomationProperties.SetItemStatus(b, doing);
        var left = TimeSpan.FromMilliseconds(150) - (DateTime.UtcNow - since);
        void Show()
        {
            // Back already (a quick answer), or busy again since.
            if (!busyButtons.TryGetValue(b, out var now) || now != was) return;
            if (b.ActualWidth > 0) { b.MinWidth = b.ActualWidth; b.MinHeight = b.ActualHeight; }
            var fg = b.Content is SymbolIcon si ? si.Foreground : b.Foreground;
            b.Content = doing == null ? Dots(fg) : Row(6, new TextBlock { Text = doing, VerticalAlignment = VerticalAlignment.Center }, Dots(fg)).Also(r => r.HorizontalAlignment = HorizontalAlignment.Center);
        }
        if (left <= TimeSpan.Zero) { if (b.IsLoaded) Show(); else b.Loaded += (_, _) => Show(); return; }
        var t = new DispatcherTimer { Interval = left };
        t.Tick += (_, _) => { t.Stop(); if (b.XamlRoot != null) Show(); };
        t.Start();
    }

    sealed record BusyWas(object Content, double MinWidth, double MinHeight, bool TabStop);
    static readonly System.Runtime.CompilerServices.ConditionalWeakTable<Button, BusyWas> busyButtons = new();

    /// <summary>A button <see cref="Busy"/> made wait, as it was: its label, size and clicks.</summary>
    public static void Unbusy(Button b)
    {
        if (!busyButtons.TryGetValue(b, out var was)) return;
        busyButtons.Remove(b);
        b.Content = was.Content;
        b.MinWidth = was.MinWidth;
        b.MinHeight = was.MinHeight;
        b.IsTabStop = was.TabStop;
        b.IsHitTestVisible = true;
        AutomationProperties.SetItemStatus(b, "");
    }

    /// <summary><see cref="Busy"/> while <paramref name="key"/>'s work runs.</summary>
    public static T BusyFor<T>(this T b, Model model, string key, string? doing) where T : Button
    {
        if (model.Running.Contains(key)) Busy(b, doing, model.Started(key));
        return b;
    }

    /// <summary>
    /// A thin bar under <paramref name="doing"/> for longer work: <paramref name="progress"/> from 0 to 1 when there's a
    /// count, else filling a step a few times a second from <paramref name="since"/>, slower as it goes.
    /// </summary>
    public static StackPanel Progress(string doing, double? progress = null, DateTime? since = null)
    {
        var bar = new ProgressBar { Maximum = 100, Value = (progress ?? 0) * 100, MinHeight = 3 };
        if (progress == null) { bar.Tag = since ?? DateTime.UtcNow; Step(bar); Tick(bar); if (!Animations) bar.Opacity = 1; }
        AutomationProperties.SetName(bar, doing);
        return Col(6, Muted(doing, 12), bar);
    }

    /// <summary>When each skeleton was first asked for, and last: one asked for again within a second is the same load.</summary>
    static readonly Dictionary<string, (DateTime First, DateTime Last)> loads = [];

    /// <summary>
    /// A first load (<paramref name="key"/> names it): nothing for about 200 ms, then three static rows shaped like the
    /// list's, a block where the icon goes, two for the title and subtitle, one for the row's button.
    /// </summary>
    public static UIElement Skeleton(string key)
    {
        var now = DateTime.UtcNow;
        var first = loads.TryGetValue(key, out var l) && now - l.Last < TimeSpan.FromSeconds(1) ? l.First : now;
        loads[key] = (first, now);
        Border Block(double w, double h, double r = 4) => new() { Width = w, Height = h, CornerRadius = new CornerRadius(r), Background = P.Line };
        var col = Col(12);
        for (var i = 0; i < 3; i++)
        {
            var text = Col(6, Block(i == 1 ? 120 : 160, 12), Block(i == 2 ? 70 : 100, 10));
            text.VerticalAlignment = VerticalAlignment.Center;
            col.Children.Add(Spread(Row(12, Block(32, 32, 8), text), Block(56, 24, 8).Also(b => b.VerticalAlignment = VerticalAlignment.Center)));
        }
        AutomationProperties.SetName(col, L("Loading"));
        var left = TimeSpan.FromMilliseconds(200) - (now - first);
        if (left > TimeSpan.Zero)
        {
            col.Opacity = 0;
            var t = new DispatcherTimer { Interval = left };
            t.Tick += (_, _) => { t.Stop(); col.Opacity = 1; };
            t.Start();
        }
        return col;
    }

    /// <summary>Back and forward arrows, and the chevron that opens a page: they point the other way right to left.</summary>
    public static Symbol BackSymbol => L10n.Rtl ? Symbol.Forward : Symbol.Back;
    public static Symbol ForwardSymbol => L10n.Rtl ? Symbol.Back : Symbol.Forward;
    public static string Chevron => L10n.Rtl ? "\uE76B" : "\uE76C";

    /// <summary>A glyph from Segoe Fluent Icons (Windows 11) or Segoe MDL2 Assets (Windows 10).</summary>
    public static FontIcon Glyph(string glyph, double size = 16, Brush? color = null) =>
        new() { Glyph = glyph, FontSize = size, Foreground = color ?? P.Accent, FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets") };

    /// <summary>A field's label in the system font, for fields whose value is monospace.</summary>
    public static TextBlock Header(string text) => new() { Text = text, FontFamily = (FontFamily)Application.Current.Resources["ContentControlThemeFontFamily"] };

    public static TextBox Field(string header, string value, Action<string> onChange, string? placeholder = null, bool mono = false)
    {
        var t = new TextBox { Header = header, Text = value, PlaceholderText = placeholder ?? "", CornerRadius = new CornerRadius(8) };
        if (mono)
        {
            // The value in monospace, its label in the system font.
            t.FontFamily = Mono;
            t.Header = Header(header);
            if (L10n.Rtl)
            {
                // An address, a code or a card number is typed left to right in Arabic too, at the side its label is on.
                t.FlowDirection = FlowDirection.LeftToRight;
                t.TextAlignment = TextAlignment.Right;
                ((TextBlock)t.Header).FlowDirection = FlowDirection.RightToLeft;
                ((TextBlock)t.Header).HorizontalAlignment = HorizontalAlignment.Right;
            }
            AutomationProperties.SetName(t, header);
        }
        t.TextChanged += (_, _) => onChange(t.Text);
        return t;
    }

    public static PasswordBox Password(string header, string value, Action<string> onChange, Action? onEnter = null)
    {
        var p = new PasswordBox { Header = Header(header), Password = value, CornerRadius = new CornerRadius(8), FontFamily = Mono };
        AutomationProperties.SetName(p, header);
        p.PasswordChanged += (_, _) => onChange(p.Password);
        if (onEnter != null) p.KeyDown += (_, e) => { if (e.Key == Windows.System.VirtualKey.Enter) { e.Handled = true; onEnter(); } };
        return p;
    }

    public static void OnEnter(Control c, Action a) =>
        c.KeyDown += (_, e) => { if (e.Key == Windows.System.VirtualKey.Enter) { e.Handled = true; a(); } };

    /// <summary>A rounded card on <c>surface</c>.</summary>
    public static Border Card(UIElement child, double padding = 16, bool selected = false) => new()
    {
        Child = child,
        Background = P.Surface,
        BorderBrush = selected ? P.Accent : P.Line,
        BorderThickness = new Thickness(selected ? 2 : 1),
        CornerRadius = new CornerRadius(12),
        Padding = new Thickness(padding),
    };

    /// <summary>A short note: a warning in warn, a plain one in muted.</summary>
    public static UIElement Note(string text, bool warn = true)
    {
        var t = T(text, 13, warn ? P.Warn : P.Muted);
        if (!warn) return t;
        var g = Spread(t);
        var icon = Glyph("\uE7BA", 14, P.Warn);
        icon.VerticalAlignment = VerticalAlignment.Top;
        icon.Margin = new Thickness(0, 2, 8, 0);
        g.ColumnDefinitions.Insert(0, new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(t, 1);
        g.Children.Add(icon);
        return g;
    }

    public static UIElement? ErrorNote(string? text) => text == null ? null : T(text, 13, P.Danger).Also(t => AutomationProperties.SetLiveSetting(t, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite));

    /// <summary>The monogram tile: the title's first letter on a tint derived from the title (never a fetched favicon).</summary>
    public static Border Monogram(string title, double size = 40)
    {
        var hash = title.ToLowerInvariant().Aggregate(7, (h, c) => unchecked(h * 31 + c)) & 0x7fffffff;
        var hue = hash % 360;
        var tile = Hsv(hue, 0.32, 0.78, P.Dark ? 0.22 : 0.35);
        var ink = Hsv(hue, P.Dark ? 0.35 : 0.55, P.Dark ? 0.9 : 0.42, 1);
        var letter = title.Trim();
        return new Border
        {
            Width = size,
            Height = size,
            CornerRadius = new CornerRadius(size / 4),
            Background = new SolidColorBrush(tile),
            Child = new TextBlock
            {
                Text = letter.Length > 0 ? char.ToUpperInvariant(letter[0]).ToString() : "?",
                Foreground = new SolidColorBrush(ink),
                FontWeight = FontWeights.SemiBold,
                FontSize = size * 0.45,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            },
        };
    }

    static Color Hsv(double h, double s, double v, double a)
    {
        var c = v * s;
        var x = c * (1 - Math.Abs(h / 60 % 2 - 1));
        var m = v - c;
        var (r, g, b) = (h / 60) switch { < 1 => (c, x, 0d), < 2 => (x, c, 0d), < 3 => (0d, c, x), < 4 => (0d, x, c), < 5 => (x, 0d, c), _ => (c, 0d, x) };
        return Color.FromArgb((byte)(a * 255), (byte)((r + m) * 255), (byte)((g + m) * 255), (byte)((b + m) * 255));
    }

    /// <summary>The strength meter under a password: a bar and "Good · 72 bits".</summary>
    public static UIElement Strength(string password)
    {
        if (password.Length == 0) return new StackPanel();
        var s = Ffi.PasswordStrength(password);
        var color = s.Level switch { 0 => P.Danger, 1 => P.Warn, _ => P.Accent };
        var bar = new ProgressBar { Value = (s.Level + 1) * 25, Foreground = color, Background = P.Line, MinHeight = 6, CornerRadius = new CornerRadius(3), VerticalAlignment = VerticalAlignment.Center };
        AutomationProperties.SetName(bar, L("Password strength"));
        return Spread(bar, Muted(Lf("{label} · {n} bits", ("label", Text.Strength(s.Level)), ("n", (int)s.Bits)), 12).Also(t => t.Margin = new Thickness(8, 0, 0, 0)));
    }

    public static T Also<T>(this T t, Action<T> a) { a(t); return t; }

    static readonly System.Runtime.CompilerServices.ConditionalWeakTable<UIElement, Border> slots = new();

    /// <summary>
    /// A control kept across redraws, in a new holder to put on the page: it leaves its last one first. The holder is
    /// remembered, not read from Parent, which is null until the control is first laid out (never, in a hidden window),
    /// and adding a control that is still somewhere else ends the process.
    /// </summary>
    public static Border Detach(this UIElement e)
    {
        if (slots.TryGetValue(e, out var last)) last.Child = null;
        var slot = new Border { Child = e };
        slots.AddOrUpdate(e, slot);
        return slot;
    }

    /// <summary>A scrolling page with a readable width.</summary>
    public static ScrollViewer Page(UIElement content, double maxWidth = 640, double padding = 24) => new()
    {
        // In a Grid: the ScrollViewer's own presenter doesn't center a child narrower than the window, so in a wide window
        // the page sat off to the right and ran past its edge.
        Content = new Grid { Children = { new Border { Child = content, MaxWidth = maxWidth, Padding = new Thickness(padding), HorizontalAlignment = HorizontalAlignment.Stretch } } },
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
    };

    public static async Task<bool> Confirm(XamlRoot root, string title, string text, string yes, bool danger = true, string? no = null)
    {
        var d = new ContentDialog
        {
            XamlRoot = root,
            Title = title,
            Content = text.Length > 0 ? T(text) : null,
            PrimaryButtonText = yes,
            CloseButtonText = no ?? L("Cancel"),

            DefaultButton = danger ? ContentDialogButton.Close : ContentDialogButton.Primary,
        }.Localized();
        if (danger) d.PrimaryButtonStyle = new Style(typeof(Button)).Also(s => s.Setters.Add(new Setter(Control.ForegroundProperty, P.Danger)));
        return await d.ShowAsync() == ContentDialogResult.Primary;
    }
}

/// <summary>Children side by side (right to left in Arabic, which layout mirrors), wrapping onto a new line when the row is full.</summary>
sealed partial class WrapPanel : Panel
{
    public double Spacing { get; set; }

    protected override Windows.Foundation.Size MeasureOverride(Windows.Foundation.Size available)
    {
        double x = 0, y = 0, line = 0, width = 0;
        foreach (var c in Children)
        {
            c.Measure(new Windows.Foundation.Size(available.Width, double.PositiveInfinity));
            if (c.Visibility == Visibility.Collapsed) continue;
            var d = c.DesiredSize;
            if (x > 0 && x + d.Width > available.Width + 0.5) { y += line + Spacing; x = 0; line = 0; } // as ArrangeOverride
            width = Math.Max(width, x + d.Width);
            x += d.Width + Spacing;
            line = Math.Max(line, d.Height);
        }
        return new Windows.Foundation.Size(width, y + line);
    }

    protected override Windows.Foundation.Size ArrangeOverride(Windows.Foundation.Size final)
    {
        double x = 0, y = 0, line = 0;
        foreach (var c in Children)
        {
            if (c.Visibility == Visibility.Collapsed) continue;
            var d = c.DesiredSize;
            if (x > 0 && x + d.Width > final.Width + 0.5) { y += line + Spacing; x = 0; line = 0; } // layout rounding
            c.Arrange(new Windows.Foundation.Rect(x, y, d.Width, d.Height));
            x += d.Width + Spacing;
            line = Math.Max(line, d.Height);
        }
        return final;
    }
}
