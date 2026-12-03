using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>One key Auto-Type presses: a character typed as itself, or a virtual key (Tab, Enter) when <see cref="Vk"/> isn't 0.</summary>
internal readonly record struct Stroke(char Char, ushort Vk);

/// <summary>What Quick Access shows and what Auto-Type types, kept apart from the windows so the tests cover it.</summary>
internal static class AutoType
{
    public const ushort Tab = 0x09, Enter = 0x0D;

    /// <summary>
    /// The username, Tab, then the password, as KeePass types them by default, without pressing Enter: the person
    /// submits the form. A login with only one of them types just that one.
    /// </summary>
    public static List<Stroke> Strokes(string username, string password)
    {
        var keys = new List<Stroke>();
        Add(keys, username);
        if (username.Length > 0 && password.Length > 0) keys.Add(new Stroke('\0', Tab));
        Add(keys, password);
        return keys;
    }

    /// <summary>Characters go as themselves (any language, emoji as their two halves); a tab or a line break in the text presses the key.</summary>
    static void Add(List<Stroke> keys, string text)
    {
        for (var i = 0; i < text.Length; i++)
        {
            switch (text[i])
            {
                case '\t': keys.Add(new Stroke('\0', Tab)); break;
                case '\r' when i + 1 < text.Length && text[i + 1] == '\n': break; // a Windows line break presses Enter once
                case '\r' or '\n': keys.Add(new Stroke('\0', Enter)); break;
                default: keys.Add(new Stroke(text[i], 0)); break;
            }
        }
    }

    /// <summary>
    /// Quick Access with nothing typed yet: the items whose title is a whole word or phrase of the title of the window it
    /// opened over ("GitHub" in "GitHub - Google Chrome", not "Git" in "Digital") come first, longest title first, then
    /// the rest in their usual order. It's only an order: a page can title itself anything, so Quick Access shows which
    /// item Enter types and where.
    /// </summary>
    public static List<ItemSummary> Rank(IEnumerable<ItemSummary> items, string windowTitle)
    {
        var all = items.ToList();
        bool Fits(ItemSummary i) => i.Title.Trim() is { Length: >= 3 } t && InWords(windowTitle, t);
        return [.. all.Where(Fits).OrderByDescending(i => i.Title.Trim().Length), .. all.Where(i => !Fits(i))];
    }

    /// <summary>
    /// <paramref name="part"/> in <paramref name="text"/>, with no letter or digit right before or after it. Ordinal, so a
    /// match is exactly as long as <paramref name="part"/> (culture rules match invisible characters anywhere).
    /// </summary>
    static bool InWords(string text, string part)
    {
        for (var at = text.IndexOf(part, StringComparison.OrdinalIgnoreCase); at >= 0; at = text.IndexOf(part, at + 1, StringComparison.OrdinalIgnoreCase))
        {
            var end = at + part.Length;
            if ((at == 0 || !char.IsLetterOrDigit(text[at - 1])) && (end >= text.Length || !char.IsLetterOrDigit(text[end]))) return true;
        }
        return false;
    }
}
