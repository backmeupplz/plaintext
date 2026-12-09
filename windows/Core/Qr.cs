using ZXing;
using ZXing.Common;

namespace Plaintext;

/// <summary>Reads QR codes out of pixels (a camera frame, an image, the screen) with ZXing, as the Android app does.</summary>
internal static class Qr
{
    /// <summary>
    /// The text of a QR code in BGRA pixels (Windows' Bgra8, rows of <paramref name="width"/> * 4 bytes), or null.
    /// Transparency reads as white, and light-on-dark codes read too. <paramref name="thorough"/>, for an image or the
    /// screen rather than every camera frame, also tries the passes below.
    /// </summary>
    public static string? Read(byte[] bgra, int width, int height, bool thorough = true)
    {
        var luma = new byte[width * height];
        for (var i = 0; i < luma.Length; i++)
        {
            var p = i * 4;
            var v = (bgra[p + 2] * 299 + bgra[p + 1] * 587 + bgra[p] * 114) / 1000 + (255 - bgra[p + 3]);
            luma[i] = (byte)Math.Min(v, 255);
        }
        var reader = new BarcodeReaderGeneric
        {
            Options = new DecodingOptions { PossibleFormats = [BarcodeFormat.QR_CODE], TryHarder = true, TryInverted = true },
        };
        var text = reader.Decode(Source(luma, width, height))?.Text;
        if (text != null || !thorough) return text;
        // About 1 in 250 of the kit's own codes, even pixel-perfect, defeat the finder-pattern search. Read as a clean,
        // upright code that fills the picture (an image or a screenshot of one), those read too; light on dark, inverted.
        var pure = new BarcodeReaderGeneric
        {
            Options = new DecodingOptions { PossibleFormats = [BarcodeFormat.QR_CODE], TryHarder = true, PureBarcode = true },
        };
        if (pure.Decode(Source(luma, width, height))?.Text is { } plain) return plain;
        for (var i = 0; i < luma.Length; i++) luma[i] = (byte)(255 - luma[i]);
        return pure.Decode(Source(luma, width, height))?.Text;
    }

    static RGBLuminanceSource Source(byte[] luma, int width, int height) => new(luma, width, height, RGBLuminanceSource.BitmapFormat.Gray8);
}
