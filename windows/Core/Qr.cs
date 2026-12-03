using ZXing;
using ZXing.Common;

namespace Plaintext;

/// <summary>Reads QR codes out of pixels (a camera frame, an image, the screen) with ZXing, as the Android app does.</summary>
internal static class Qr
{
    /// <summary>
    /// The text of a QR code in BGRA pixels (Windows' Bgra8, rows of <paramref name="width"/> * 4 bytes), or null.
    /// Transparency reads as white, and light-on-dark codes read too.
    /// </summary>
    public static string? Read(byte[] bgra, int width, int height)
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
        return reader.Decode(new RGBLuminanceSource(luma, width, height, RGBLuminanceSource.BitmapFormat.Gray8))?.Text;
    }
}
