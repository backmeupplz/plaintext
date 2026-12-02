using System.Text.Json;
using uniffi.plaintext_ffi;

namespace Plaintext;

internal enum GenKind { Random, Words, Pin }

/// <summary>
/// Whose password: an account's starts on memorable words (it gets typed) and can't be a PIN, which is always too weak
/// for one; an item's starts on random characters.
/// </summary>
internal enum GenScope { Account, Item }

/// <summary>The generator's settings, remembered per <see cref="GenScope"/>.</summary>
internal sealed record GenOptions(
    GenKind Kind,
    int Length = 20,
    int PinLength = 6,
    int Words = 4,
    bool Digits = true,
    bool Symbols = true,
    string Separator = "-",
    bool Capitalize = false,
    bool Number = false)
{
    public static readonly (string Value, string Name)[] Separators =
        [("-", "Hyphens"), (".", "Periods"), ("_", "Underscores"), (" ", "Spaces"), (",", "Commas")];

    public static GenKind[] Kinds(GenScope s) => s == GenScope.Account ? [GenKind.Random, GenKind.Words] : [GenKind.Random, GenKind.Words, GenKind.Pin];

    public Recipe Recipe() => Kind switch
    {
        GenKind.Random => new Recipe.Random((uint)Length, Digits, Symbols),
        GenKind.Words => new Recipe.Memorable((uint)Words, Separator, Capitalize, Number),
        _ => new Recipe.Pin((uint)PinLength),
    };

    public static GenOptions Load(Store store, GenScope scope)
    {
        var d = new GenOptions(scope == GenScope.Account ? GenKind.Words : GenKind.Random);
        try
        {
            if (store.Raw("gen." + scope) is not string s) return d;
            var o = JsonSerializer.Deserialize<GenOptions>(s);
            if (o == null) return d;
            return d with
            {
                Kind = Kinds(scope).Contains(o.Kind) ? o.Kind : d.Kind,
                Length = Math.Clamp(o.Length, 8, 64),
                PinLength = Math.Clamp(o.PinLength, 4, 12),
                Words = Math.Clamp(o.Words, 3, 10),
                Digits = o.Digits,
                Symbols = o.Symbols,
                Separator = Separators.Any(x => x.Value == o.Separator) ? o.Separator : d.Separator,
                Capitalize = o.Capitalize,
                Number = o.Number,
            };
        }
        catch (JsonException) { return d; }
    }

    public void Save(Store store, GenScope scope) => store.SetRaw("gen." + scope, JsonSerializer.Serialize(this));

    /// <summary>
    /// A new password from the last settings used for <paramref name="scope"/>. A new item (<paramref name="prefill"/>)
    /// never starts with a PIN, so a PIN picked for a card doesn't become every new login's password.
    /// </summary>
    public static string For(Store store, GenScope scope, bool prefill = false)
    {
        var o = Load(store, scope);
        if (prefill && o.Kind == GenKind.Pin) o = o with { Kind = GenKind.Random };
        return Ffi.GeneratePassword(o.Recipe());
    }
}
