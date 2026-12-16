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
        if (mono) t.FontFamily = Mono;
        return t;
    }

    public static TextBlock Muted(string text, double size = 13) => T(text, size, P.Muted);
    public static TextBlock Label(string text) => T(text, 12, P.Muted, semibold: true);
    public static TextBlock Title(string text, double size = 28) => T(text, size, semibold: true);

    /// <summary>The wordmark: <c>plain</c> in fg and <c>text</c> in accent, monospace, bold.</summary>
    public static TextBlock Wordmark(double size)
    {
        var t = new TextBlock { FontFamily = Mono, FontSize = size, FontWeight = FontWeights.Bold };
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
        Link("Send feedback", () => Feedback.Send(model)).Also(l => { l.HorizontalAlignment = HorizontalAlignment.Center; l.FontSize = 12; l.Foreground = P.Muted; });

    public static HyperlinkButton Link(string text, Action onClick)
    {
        var b = new HyperlinkButton { Content = text, HorizontalAlignment = HorizontalAlignment.Center };
        b.Click += (_, _) => onClick();
        return b;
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
        AutomationProperties.SetName(bar, "Password strength");
        return Spread(bar, Muted($"{Text.Strength(s.Level)} · {(int)s.Bits} bits", 12).Also(t => t.Margin = new Thickness(8, 0, 0, 0)));
    }

    public static T Also<T>(this T t, Action<T> a) { a(t); return t; }

    /// <summary>Takes a kept element off its old place before it goes in a new one, or XAML throws.</summary>
    public static T Detach<T>(this T e) where T : UIElement
    {
        switch ((e as FrameworkElement)?.Parent)
        {
            case Panel p: p.Children.Remove(e); break;
            case Border b: b.Child = null; break;
            case ContentControl c: c.Content = null; break;
        }
        return e;
    }

    /// <summary>A scrolling page with a readable width.</summary>
    public static ScrollViewer Page(UIElement content, double maxWidth = 640, double padding = 24) => new()
    {
        Content = new Border { Child = content, MaxWidth = maxWidth, Padding = new Thickness(padding), HorizontalAlignment = HorizontalAlignment.Stretch },
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
    };

    public static async Task<bool> Confirm(XamlRoot root, string title, string text, string yes, bool danger = true, string no = "Cancel")
    {
        var d = new ContentDialog
        {
            XamlRoot = root,
            Title = title,
            Content = text.Length > 0 ? T(text) : null,
            PrimaryButtonText = yes,
            CloseButtonText = no,
            DefaultButton = danger ? ContentDialogButton.Close : ContentDialogButton.Primary,
        };
        if (danger) d.PrimaryButtonStyle = new Style(typeof(Button)).Also(s => s.Setters.Add(new Setter(Control.ForegroundProperty, P.Danger)));
        return await d.ShowAsync() == ContentDialogResult.Primary;
    }
}
