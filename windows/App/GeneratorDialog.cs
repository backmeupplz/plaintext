using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>The generator: a live preview with its strength, another one, copy, the options and Use.</summary>
static class GeneratorDialog
{
    /// <summary>The password the person picked with Use, or null.</summary>
    public static async Task<string?> Show(XamlRoot root, Model model, GenScope scope)
    {
        var opts = GenOptions.Load(model.Store, scope);
        var password = Ffi.GeneratePassword(opts.Recipe());
        var preview = Card(T(password, 18, mono: true), 16);
        preview.Background = P.Code;
        var meter = new ContentControl { HorizontalContentAlignment = HorizontalAlignment.Stretch };
        var note = new ContentControl();
        var options = Col(8);
        var dialog = new ContentDialog
        {
            XamlRoot = root,
            Title = "Generate a password",
            PrimaryButtonText = "Use",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary,
        };
        Button copy = null!;

        void Set(GenOptions o, bool rebuild = false)
        {
            opts = o;
            o.Save(model.Store, scope);
            password = Ffi.GeneratePassword(o.Recipe());
            ((TextBlock)preview.Child).Text = password;
            meter.Content = Strength(password);
            copy.Content = "Copy";
            // An account password must be at least fair (what signup and change password ask for).
            var tooWeak = scope == GenScope.Account && Ffi.PasswordStrength(password).Level < 1;
            note.Content = tooWeak ? Note("Too weak for your account password. Make it longer or add digits or symbols.") : null;
            dialog.IsPrimaryButtonEnabled = !tooWeak;
            if (rebuild) Options();
        }

        Slider Number(string label, int value, int min, int max, Func<int, GenOptions> with)
        {
            var s = new Slider { Header = $"{label} {value}", Minimum = min, Maximum = max, Value = value, StepFrequency = 1, SnapsTo = Microsoft.UI.Xaml.Controls.Primitives.SliderSnapsTo.StepValues };
            AutomationProperties.SetName(s, label);
            s.ValueChanged += (_, e) =>
            {
                var v = (int)e.NewValue;
                s.Header = $"{label} {v}";
                Set(with(v));
            };
            return s;
        }

        ToggleSwitch Switch(string label, bool on, Func<bool, GenOptions> with) =>
            new ToggleSwitch { Header = null, OnContent = label, OffContent = label, IsOn = on }.Also(t =>
            {
                AutomationProperties.SetName(t, label);
                t.Toggled += (_, _) => Set(with(t.IsOn));
            });

        void Options()
        {
            options.Children.Clear();
            var kinds = GenOptions.Kinds(scope);
            var seg = new RadioButtons { MaxColumns = kinds.Length };
            foreach (var k in kinds) seg.Items.Add(k switch { GenKind.Random => "Characters", GenKind.Words => "Words", _ => "PIN" });
            seg.SelectedIndex = Array.IndexOf(kinds, opts.Kind);
            AutomationProperties.SetName(seg, "Kind of password");
            seg.SelectionChanged += (_, _) => { if (seg.SelectedIndex >= 0 && kinds[seg.SelectedIndex] != opts.Kind) Set(opts with { Kind = kinds[seg.SelectedIndex] }, rebuild: true); };
            options.Children.Add(seg);
            switch (opts.Kind)
            {
                case GenKind.Random:
                    options.Children.Add(Number("Length", opts.Length, 8, 64, v => opts with { Length = v }));
                    options.Children.Add(Switch("Digits", opts.Digits, v => opts with { Digits = v }));
                    options.Children.Add(Switch("Symbols", opts.Symbols, v => opts with { Symbols = v }));
                    break;
                case GenKind.Words:
                    options.Children.Add(Number("Words", opts.Words, 3, 10, v => opts with { Words = v }));
                    var sep = new ComboBox { Header = "Separator", ItemsSource = GenOptions.Separators.Select(x => x.Name).ToList() };
                    sep.SelectedIndex = Array.FindIndex(GenOptions.Separators, x => x.Value == opts.Separator);
                    sep.SelectionChanged += (_, _) => Set(opts with { Separator = GenOptions.Separators[sep.SelectedIndex].Value });
                    options.Children.Add(sep);
                    options.Children.Add(Switch("Capitalize", opts.Capitalize, v => opts with { Capitalize = v }));
                    options.Children.Add(Switch("Add a number", opts.Number, v => opts with { Number = v }));
                    break;
                default:
                    options.Children.Add(Number("Length", opts.PinLength, 4, 12, v => opts with { PinLength = v }));
                    break;
            }
        }

        copy = Secondary("Copy", () => { model.Copy(password, "Password"); copy.Content = "Copied"; }, icon: Symbol.Copy);
        var buttons = new Grid { ColumnSpacing = 8 };
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        buttons.Children.Add(Secondary("Another one", () => Set(opts), icon: Symbol.Refresh));
        Grid.SetColumn(copy, 1);
        buttons.Children.Add(copy);
        Set(opts, rebuild: true);
        dialog.Content = new ScrollViewer { Content = Col(12, preview, meter, buttons, options, note), MinWidth = 380 };
        return await dialog.ShowAsync() == ContentDialogResult.Primary ? password : null;
    }
}
