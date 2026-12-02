using System.Globalization;
using System.Text;
using QRCoder;

namespace Plaintext;

/// <summary>
/// The printable Emergency Kit: Secret Key, server, username, a blank line for the password, and the sign-in QR for a
/// new device, laid out as the Android and Apple apps lay it out. It's a one-page PDF written here by hand (standard
/// fonts, no files on disk), so it needs no PDF library.
/// </summary>
internal static class Kit
{
    /// <summary>The kit as text, for a password manager or a note: everything but the password and the QR code.</summary>
    public static string AsText(string secretKey, string server, string username) =>
        $"Plaintext Emergency Kit\nServer: {server}\nUsername: {username}\nSecret Key: {secretKey}";

    const float W = 612, H = 792, Left = 48, Width = W - 96;

    public static byte[] Pdf(string secretKey, string server, string username, DateTime? created = null)
    {
        var c = new StringBuilder();
        var y = 72f;
        // The wordmark: "plain" in black, "text" in Plaintext's green.
        Draw(c, "plain", "F4", 30, Left, y, Black);
        Draw(c, "text", "F4", 30, Left + Courier(30, "plain"), y, Green);
        Draw(c, "Emergency Kit", "F2", 20, W - 48 - Helvetica(20, "Emergency Kit", bold: true), y, Black);
        y += 26;
        var date = (created ?? DateTime.Now).ToString("MMMM d, yyyy", CultureInfo.InvariantCulture);
        y = Para(c, $"Created for {username} on {date}.", "F1", 12, Left, y, Width, Gray) + 14;
        y = Para(c, "Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server. Keep this page somewhere safe, like with your passport.", "F1", 13, Left, y, Width, Black) + 20;
        void Row(string name, string value)
        {
            Draw(c, name, "F2", 10, Left, y + 10, Gray);
            y = Para(c, value, "F3", 15, Left, y + 16, Width, Black) + 18;
        }
        Row("SERVER", server);
        Row("USERNAME", username);
        Draw(c, "SECRET KEY", "F2", 10, Left, y + 10, Gray);
        var keyLines = Wrap(secretKey, 19, Width - 24, mono: true);
        var keyHeight = keyLines.Count * 19 * 1.2f;
        Rect(c, Left, y + 18, Width, keyHeight + 24, Code);
        Para(c, secretKey, "F4", 19, Left + 12, y + 30, Width - 24, Black);
        y += 18 + keyHeight + 24 + 24;
        Draw(c, "PASSWORD", "F2", 10, Left, y + 10, Gray);
        c.Append($"0 g 1 w {N(Left)} {N(H - (y + 50))} m {N(Left + Width)} {N(H - (y + 50))} l S\n");
        y = Para(c, "Write it here, by hand, only if you keep this page locked away.", "F1", 10, Left, y + 56, Width, Gray) + 28;
        Qr(c, Ffi.DeviceCode(server, username, secretKey), Left, y, 130);
        var tx = Left + 148;
        var ty = Para(c, "Sign in on a new device", "F2", 13, tx, y, Width - 148, Black) + 6;
        Para(c, "Choose Sign in, then Scan from another device, and scan this code. It holds your server, username and Secret Key, but not your password.", "F1", 12, tx, ty, Width - 148, Black);
        return Document(c.ToString());
    }

    static readonly (float R, float G, float B) Black = (0, 0, 0), Gray = (0.4f, 0.4f, 0.373f), Green = (0.122f, 0.478f, 0.302f), Code = (0.937f, 0.933f, 0.906f);

    static string N(float v) => v.ToString("0.##", CultureInfo.InvariantCulture);

    /// <summary>One line of text with its baseline at <paramref name="y"/> from the top.</summary>
    static void Draw(StringBuilder c, string text, string font, float size, float x, float y, (float R, float G, float B) color) =>
        c.Append($"BT {N(color.R)} {N(color.G)} {N(color.B)} rg /{font} {N(size)} Tf {N(x)} {N(H - y)} Td ({Escape(text)}) Tj ET\n");

    /// <summary>A wrapped paragraph whose top is at <paramref name="y"/>; returns its bottom.</summary>
    static float Para(StringBuilder c, string text, string font, float size, float x, float y, float width, (float, float, float) color)
    {
        var lines = Wrap(text, size, width, mono: font is "F3" or "F4", bold: font is "F2" or "F4");
        var lh = size * 1.2f;
        for (var i = 0; i < lines.Count; i++) Draw(c, lines[i], font, size, x, y + size * 0.95f + i * lh, color);
        return y + lines.Count * lh;
    }

    static List<string> Wrap(string text, float size, float width, bool mono, bool bold = false)
    {
        float Measure(string s) => mono ? Courier(size, s) : Helvetica(size, s, bold);
        var lines = new List<string>();
        var line = "";
        foreach (var word in text.Split(' '))
        {
            var next = line.Length == 0 ? word : line + " " + word;
            if (Measure(next) <= width || line.Length == 0) { line = next; continue; }
            lines.Add(line);
            line = word;
        }
        // A word wider than the line (a long server address): broken by characters.
        var result = new List<string>();
        foreach (var l in lines.Append(line))
        {
            var rest = l;
            while (Measure(rest) > width && rest.Length > 1)
            {
                var n = rest.Length - 1;
                while (n > 1 && Measure(rest[..n]) > width) n--;
                result.Add(rest[..n]);
                rest = rest[n..];
            }
            result.Add(rest);
        }
        return result;
    }

    static float Courier(float size, string s) => s.Length * 0.6f * size;

    // ponytail: an average Helvetica width (0.56 em, 0.6 bold) instead of the font's metrics table; lines may wrap a
    // word early, never late, so nothing runs off the page.
    static float Helvetica(float size, string s, bool bold) => s.Length * (bold ? 0.6f : 0.56f) * size;

    static void Rect(StringBuilder c, float x, float y, float w, float h, (float R, float G, float B) color) =>
        c.Append($"{N(color.R)} {N(color.G)} {N(color.B)} rg {N(x)} {N(H - y - h)} {N(w)} {N(h)} re f\n");

    static void Qr(StringBuilder c, string text, float x, float y, float size)
    {
        using var gen = new QRCodeGenerator();
        using var data = gen.CreateQrCode(text, QRCodeGenerator.ECCLevel.M);
        var m = data.ModuleMatrix;
        var cell = size / m.Count;
        c.Append("0 g\n");
        for (var r = 0; r < m.Count; r++)
            for (var col = 0; col < m[r].Length; col++)
                if (m[r][col]) c.Append($"{N(x + col * cell)} {N(H - y - (r + 1) * cell)} {N(cell)} {N(cell)} re\n");
        c.Append("f\n");
    }

    /// <summary>PDF strings are bytes: anything outside Latin-1 becomes "?", and the delimiters are escaped.</summary>
    static string Escape(string s)
    {
        var b = new StringBuilder();
        foreach (var ch in s)
        {
            if (ch is '\\' or '(' or ')') b.Append('\\');
            b.Append(ch is >= ' ' and <= 'ÿ' ? ch : '?');
        }
        return b.ToString();
    }

    static byte[] Document(string content)
    {
        string[] objects =
        [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            $"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] /Resources << /Font << /F1 5 0 R /F2 6 0 R /F3 7 0 R /F4 8 0 R >> >> /Contents 4 0 R >>",
            $"<< /Length {Encoding.Latin1.GetByteCount(content)} >>\nstream\n{content}endstream",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>",
        ];
        var pdf = new StringBuilder("%PDF-1.4\n");
        var offsets = new List<int>();
        for (var i = 0; i < objects.Length; i++)
        {
            offsets.Add(Encoding.Latin1.GetByteCount(pdf.ToString()));
            pdf.Append($"{i + 1} 0 obj\n{objects[i]}\nendobj\n");
        }
        var xref = Encoding.Latin1.GetByteCount(pdf.ToString());
        pdf.Append($"xref\n0 {objects.Length + 1}\n0000000000 65535 f \n");
        foreach (var o in offsets) pdf.Append($"{o:D10} 00000 n \n");
        pdf.Append($"trailer\n<< /Size {objects.Length + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        return Encoding.Latin1.GetBytes(pdf.ToString());
    }
}
