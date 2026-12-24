using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.Devices.Geolocation;
using uniffi.plaintext_ffi;
using static Plaintext.Ui;

namespace Plaintext;

/// <summary>Where this PC is (DESIGN "Locations and Nearby"): asked of Windows only when Nearby is open or <i>Use my
/// current location</i> is pressed, and kept nowhere but in the list or the field it was asked for.</summary>
static class Location
{
    /// <summary>Asked once; the first time, Windows may ask the person. On the window's thread, as Windows wants.</summary>
    public static async Task<(Fix, Position?)> Find(Model model)
    {
#if SCREENSHOTS
        // For checking the UI: "lat,lon", or anything else for refused.
        if (Environment.GetEnvironmentVariable("PLAINTEXT_LOCATION") is string set)
            return set.Split(',') is [var lat, var lon] ? (Fix.Found, new Position(double.Parse(lat, System.Globalization.CultureInfo.InvariantCulture), double.Parse(lon, System.Globalization.CultureInfo.InvariantCulture), 20)) : (Fix.Denied, null);
#endif
        model.External = true; // Windows' question taking the focus doesn't lock Plaintext
        try
        {
            // Windows can leave either unanswered (its question ignored, or location off for the whole PC): not for ever.
            if (await Geolocator.RequestAccessAsync().AsTask().WaitAsync(TimeSpan.FromMinutes(1)) == GeolocationAccessStatus.Denied) return (Fix.Denied, null);
            var at = (await new Geolocator().GetGeopositionAsync().AsTask().WaitAsync(TimeSpan.FromSeconds(30))).Coordinate;
            return (Fix.Found, new Position(at.Point.Position.Latitude, at.Point.Position.Longitude, at.Accuracy));
        }
        catch (UnauthorizedAccessException) { return (Fix.Denied, null); }
        catch (Exception) { return (Fix.Failed, null); } // turned off for the PC, no sensor and no network, or too slow
        finally { Files.Returned(model); }
    }

    public static void OpenSettings() => _ = Windows.System.Launcher.LaunchUriAsync(new Uri("ms-settings:privacy-location"));

    /// <summary><i>Use my current location</i> under a location's <paramref name="box"/>, and what Nearby needs of it.</summary>
    public static UIElement Tools(Model model, TextBox box)
    {
        var note = Muted("", 12);
        void Say(string text) { note.Text = text; note.Visibility = text.Length > 0 ? Visibility.Visible : Visibility.Collapsed; }
        void Hint() => Say(box.Text.Trim().Length == 0 ? ""
            : Ffi.LocationParts(box.Text).Lat != null ? L("Nearby shows this item when you’re within a kilometer of here.")
            : L("An address alone doesn’t show in Nearby. Use your current location, or paste coordinates or a link from a maps app."));
        Hint();
        box.TextChanged += (_, _) => Hint();
        var here = Secondary(L("Use my current location"), () => { });
        here.HorizontalAlignment = HorizontalAlignment.Left;
        here.Click += async (_, _) =>
        {
            var epoch = model.Epoch;
            Busy(here, L("Finding where you are…"), DateTime.UtcNow);
            var (fix, at) = await model.Locate();
            Unbusy(here);
            // Locked, or the field was taken off or drawn afresh since: its box is nobody's.
            if (model.Locked || model.Epoch != epoch || !here.IsLoaded) return;
            if (at != null) box.Text = Ffi.LocationMoved(box.Text, at.Lat, at.Lon);
            else Say(fix == Fix.Denied
                ? L("Plaintext can’t see where you are. Allow location for Plaintext in this device’s settings, then try again.")
                : L("Couldn’t find where you are. Check that location is turned on for this device, then try again."));
        };
        return Col(6, here, note);
    }
}
