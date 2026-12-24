//! Where an item belongs: its `location` fields, and which items are near a position (DESIGN "Locations and Nearby").
//! A location is one line of text, an address, coordinates or both (`Alexanderplatz 1, Berlin (52.52190, 13.41320)`), so an
//! app from before it shows, edits, searches, sends and exports it like any other text.

use crate::item::{Item, Section};

/// The field type.
pub const KIND: &str = "location";
/// *Nearby* has what's at most this far away, in meters, plus how far off the device's position may be.
pub const NEAR: f64 = 1000.0;
/// A position's error counts up to here: a phone allowed only its approximate location is off by a few kilometers, and a
/// computer placed by its internet address by more, which says nothing about what's near.
pub const ERROR_MAX: f64 = 10_000.0;
/// The longest location that's looked at. Whoever can write to a vault wrote it.
const MAX: usize = 4096;

/// Latitude and longitude in degrees (WGS 84).
pub type At = (f64, f64);

fn at(lat: f64, lon: f64) -> Option<At> {
    // 0, 0 is what map addresses say for "nowhere" (`geo:0,0?q=…`).
    (lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0)).then_some((lat, lon))
}

/// `52.5219`, `-13.4`, `52.5219° N`, `13.4° W`. With `exact`, only with decimals, so "Rooms 12, 14" is no place.
fn degrees(s: &str, neg: char, pos: char, exact: bool) -> Option<f64> {
    let s = s.trim();
    let (n, sign) = match s.chars().last()?.to_ascii_uppercase() {
        c if c == neg => (&s[..s.len() - 1], -1.0),
        c if c == pos => (&s[..s.len() - 1], 1.0),
        _ => (s, 1.0),
    };
    let n = n.trim().trim_end_matches('°').trim();
    // Digits, one point and a minus only: `f64` also reads `inf` and `1e5`.
    let digits = n.strip_prefix(['-', '−']).unwrap_or(n);
    let plain = digits.starts_with(|c: char| c.is_ascii_digit()) && digits.chars().all(|c| c.is_ascii_digit() || c == '.');
    if !plain || (exact && digits.split_once('.').is_none_or(|(_, d)| d.is_empty())) {
        return None;
    }
    let n = digits.parse::<f64>().ok()? * if digits.len() < n.len() { -1.0 } else { 1.0 };
    Some(n * sign)
}

fn pair(s: &str, exact: bool) -> Option<At> {
    let (a, b) = s.split_once(',')?;
    at(degrees(a, 'S', 'N', exact)?, degrees(b, 'W', 'E', exact)?)
}

/// The place a maps app's or site's address names, if it names one by its coordinates (`geo:`, Apple Maps, Google Maps,
/// OpenStreetMap, Bing). Only read, never opened.
fn from_url(s: &str) -> Option<At> {
    if let Some(rest) = s.get(..4).filter(|p| p.eq_ignore_ascii_case("geo:")).map(|_| &s[4..]) {
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let path = path.split(';').next().unwrap_or_default();
        let two = |s: &str| {
            let mut n = s.splitn(3, ',');
            pair(&format!("{},{}", n.next()?, n.next()?), false)
        };
        return two(path).or_else(|| two(query.strip_prefix("q=")?.split('(').next()?));
    }
    let (_, rest) = s.split_once("://").filter(|(scheme, _)| scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))?;
    let number = |s: &str| s.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).collect::<String>();
    // Google's pin, which its `@` (the middle of the map) isn't.
    let pin = || {
        let (_, p) = rest.rsplit_once("!3d")?;
        let lat = number(p);
        pair(&format!("{lat},{}", number(p[lat.len()..].strip_prefix("!4d")?)), true)
    };
    let (path, tail) = rest.split_once('?').unwrap_or((rest, ""));
    let (query, _) = tail.split_once('#').unwrap_or((tail, ""));
    let param = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).map(|v| v.replace("%2C", ",").replace("%2c", ",").replace(['+', '~'], ","));
    // `52.5,+13.4` has two separators.
    let named = |name: &str| pair(&param(name)?.replace(",,", ","), true);
    let osm = || pair(&format!("{},{}", param("mlat")?, param("mlon")?), true);
    let map = || {
        let mut p = rest.split_once("#map=")?.1.split(['/', '&']);
        pair(&format!("{},{}", p.nth(1)?, p.next()?), true)
    };
    let middle = || {
        let mut p = path.split_once("/@")?.1.split(',');
        pair(&format!("{},{}", p.next()?, p.next()?), true)
    };
    let params = || ["coordinate", "ll", "q", "query", "cp"].iter().find_map(|n| named(n));
    pin().or_else(osm).or_else(params).or_else(map).or_else(middle)
}

/// A location's address and coordinates, either of which may be missing.
pub fn parse(value: &str) -> (&str, Option<At>) {
    let v = value.trim();
    if v.len() > MAX {
        return (v, None);
    }
    if let Some((address, p)) = v.strip_suffix(')').and_then(|v| v.rsplit_once('('))
        && let Some(p) = pair(p, true)
    {
        return (address.trim(), Some(p));
    }
    match pair(v, true).or_else(|| from_url(v)) {
        Some(p) => ("", Some(p)),
        None => (v, None),
    }
}

/// `value` moved to `lat`, `lon`: its address stays. Five decimals are about a meter.
pub fn moved(value: &str, lat: f64, lon: f64) -> String {
    let p = format!("{lat:.5}, {lon:.5}");
    match parse(value) {
        ("", _) => p,
        (address, _) => format!("{} ({p})", one_line(address)),
    }
}

fn one_line(s: &str) -> String {
    s.lines().map(|l| l.trim().trim_end_matches(',')).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", ")
}

/// A location as it's saved: on one line, and a map's address or `52.5° N, 13.4° E` as plain coordinates.
pub fn tidy(value: &str) -> String {
    match parse(value) {
        ("", Some((lat, lon))) => moved("", lat, lon),
        _ => one_line(value),
    }
}

/// The locations with coordinates among an item's fields.
fn places(it: &Item) -> impl Iterator<Item = At> + '_ {
    of(&it.sections).filter_map(|v| parse(v).1)
}

fn of(sections: &[Section]) -> impl Iterator<Item = &str> {
    sections.iter().flat_map(|s| &s.fields).filter(|f| f.kind == KIND).map(|f| f.value.as_str())
}

/// Whether *Nearby* could ever show it.
pub fn placed(it: &Item) -> bool {
    places(it).next().is_some()
}

/// Meters between two places, along the ground of a round Earth (off by at most 0.6 %).
pub fn distance(a: At, b: At) -> f64 {
    let half = |x: f64, y: f64| ((x - y).to_radians() / 2.0).sin().powi(2);
    let h = half(a.0, b.0) + a.0.to_radians().cos() * b.0.to_radians().cos() * half(a.1, b.1);
    2.0 * 6_371_008.8 * h.clamp(0.0, 1.0).sqrt().asin()
}

/// How far `it` is from `here`, in meters, when that's near: `NEAR`, and what the position may be off by (`error`, in
/// meters). Of several locations, the closest.
pub fn near(it: &Item, here: At, error: f64) -> Option<f64> {
    let error = if error > 0.0 { error.min(ERROR_MAX) } else { 0.0 };
    let d = places(it).map(|p| distance(here, p)).min_by(f64::total_cmp)?;
    (d <= NEAR + error).then_some(d)
}

/// The address that shows a location on a map: `apple` (Apple Maps), `android` (its `geo:`, which searches too), `geo`
/// (a plain one, only with coordinates) or `osm` (openstreetmap.org). None when there's nothing to show.
pub fn link(value: &str, maps: &str) -> Option<String> {
    use crate::feedback::encode;
    let (address, p) = parse(value);
    let ll = p.map(|(lat, lon)| format!("{lat:.5},{lon:.5}"));
    if address.is_empty() && ll.is_none() {
        return None;
    }
    let a = encode(address);
    Some(match (maps, ll) {
        ("apple", None) => format!("https://maps.apple.com/?address={a}"),
        ("apple", Some(ll)) if a.is_empty() => format!("https://maps.apple.com/?ll={ll}&q={ll}"),
        ("apple", Some(ll)) => format!("https://maps.apple.com/?ll={ll}&q={a}"),
        ("android", None) => format!("geo:0,0?q={a}"),
        ("android", Some(ll)) if a.is_empty() => format!("geo:{ll}?q={ll}"),
        // The name in the pin's parentheses can hold none of its own.
        ("android", Some(ll)) => format!("geo:{ll}?q={ll}({})", encode(&address.replace(['(', ')'], " "))),
        ("geo", ll) => format!("geo:{}", ll?),
        (_, None) => format!("https://www.openstreetmap.org/search?query={a}"),
        (_, Some(_)) => {
            let (lat, lon) = p?;
            format!("https://www.openstreetmap.org/?mlat={lat:.5}&mlon={lon:.5}#map=17/{lat:.5}/{lon:.5}")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Field;

    const HERE: At = (52.5219, 13.4132);

    fn at_place(values: &[&str]) -> Item {
        let fields = values.iter().map(|v| Field { label: "Location".into(), kind: KIND.into(), value: (*v).into(), ..Default::default() }).collect();
        Item { sections: vec![Section { title: String::new(), fields }], ..Default::default() }
    }

    #[test]
    fn reads_what_people_and_maps_write() {
        for (v, address) in [
            ("52.5219, 13.4132", ""),
            ("52.5219,13.4132", ""),
            (" 52.5219° N, 13.4132° E ", ""),
            ("Alexanderplatz 1, Berlin (52.52190, 13.41320)", "Alexanderplatz 1, Berlin"),
            ("Gym (back door) (52.52190, 13.41320)", "Gym (back door)"),
            ("geo:52.5219,13.4132", ""),
            ("geo:52.5219,13.4132,30;u=35", ""),
            ("GEO:0,0?q=52.5219,13.4132(Gym)", ""),
            ("https://maps.apple.com/?ll=52.5219,13.4132&q=Gym", ""),
            ("https://maps.apple.com/place?coordinate=52.5219%2C13.4132&name=Gym", ""),
            ("https://www.google.com/maps/place/Gym/@52.5000,13.4000,17z/data=!3m1!4b1!4m6!3m5!1s0x0:0x1!8m2!3d52.5219!4d13.4132!16s", ""),
            ("https://www.google.com/maps/@52.5219,13.4132,17z", ""),
            ("https://www.google.com/maps/search/?api=1&query=52.5219%2C13.4132", ""),
            ("https://www.openstreetmap.org/?mlat=52.5219&mlon=13.4132#map=17/52.5/13.4", ""),
            ("https://www.openstreetmap.org/#map=17/52.5219/13.4132", ""),
            ("https://www.bing.com/maps?cp=52.5219~13.4132&lvl=16", ""),
        ] {
            assert_eq!(parse(v), (address, Some(HERE)), "{v}");
        }
        assert_eq!(parse("33.8568° S, 151.2153° E").1, Some((-33.8568, 151.2153)));
        assert_eq!(parse("-33.8568, -70.5").1, Some((-33.8568, -70.5)));
    }

    #[test]
    fn everything_else_is_an_address() {
        for v in ["", "Rooms 12, 14", "Flat 3 (12, 14)", "95.5, 13.4", "52.5, 190.1", "inf, nan", "1e1.5, 2.5", "https://maps.app.goo.gl/abc", "geo:0,0?q=Berlin", "geo:", "()", "(,)", "°, °", "https://x.com/@,", "https://x.com/!3d!4d", "é,é"] {
            assert_eq!(parse(v), (v, None), "{v}");
        }
        assert_eq!(parse(&format!("{}(52.5219, 13.4132)", "a".repeat(MAX))).1, None);
    }

    #[test]
    fn moving_and_tidying() {
        assert_eq!(moved("", HERE.0, HERE.1), "52.52190, 13.41320");
        assert_eq!(moved("1.5, 2.5", HERE.0, HERE.1), "52.52190, 13.41320");
        assert_eq!(moved("Gym (1.5, 2.5)", HERE.0, HERE.1), "Gym (52.52190, 13.41320)");
        assert_eq!(moved("Main St 5,\nBerlin", HERE.0, HERE.1), "Main St 5, Berlin (52.52190, 13.41320)");
        assert_eq!(tidy("geo:52.5219,13.4132"), "52.52190, 13.41320");
        assert_eq!(tidy(" Main St 5\r\n\r\n10115 Berlin\n"), "Main St 5, 10115 Berlin");
        for v in ["", "Gym (52.52190, 13.41320)", "52.52190, 13.41320", "Main St 5"] {
            assert_eq!(tidy(v), v);
        }
    }

    #[test]
    fn near_is_a_kilometer_and_the_position_s_error() {
        let gym = at_place(&["52.5219, 13.4132"]);
        assert_eq!(near(&gym, HERE, 0.0), Some(0.0));
        // A thousandth of a degree of latitude is 111 m.
        let (in_reach, out) = ((52.5219 + 0.0089, 13.4132), (52.5219 + 0.0091, 13.4132));
        assert!(near(&gym, in_reach, 0.0).is_some_and(|d| (985.0..1000.0).contains(&d)) && near(&gym, out, 0.0).is_none());
        assert!(near(&gym, out, 50.0).is_some(), "a position that may be 50 m off");
        assert!(near(&gym, (52.60, 13.4132), 1e9).is_some() && near(&gym, (48.1, 11.5), 1e9).is_none(), "however bad the position, 11 km at most");
        assert!(near(&gym, out, f64::NAN).is_none() && near(&gym, out, -1.0).is_none());
        // The closest of several, an address alone never, nor coordinates in another type of field.
        assert_eq!(near(&at_place(&["48.1, 11.5", "Somewhere", "52.5219, 13.4132"]), HERE, 0.0), Some(0.0));
        assert!(near(&at_place(&["Alexanderplatz 1"]), HERE, 0.0).is_none() && !placed(&at_place(&["Alexanderplatz 1"])) && placed(&gym));
        let mut text = gym.clone();
        text.sections[0].fields[0].kind = "text".into();
        assert!(!placed(&text));
    }

    #[test]
    fn distances() {
        let close = |a: At, b: At, m: f64| (distance(a, b) - m).abs() < m * 0.01;
        assert!(close((52.52, 13.405), (48.1372, 11.5756), 504_000.0), "Berlin to Munich");
        // Across the date line and over a pole it's still the short way.
        assert!(close((0.0, 179.9999), (0.0, -179.9999), 22.24));
        assert!(close((89.9999, 0.0), (89.9999, 180.0), 22.24));
        assert!(close((0.0, 0.0), (0.0, 180.0), 20_015_000.0));
    }

    #[test]
    fn links() {
        let l = |v, m| link(v, m).unwrap_or_default();
        assert_eq!(l("Gym & Spa (52.5219, 13.4132)", "apple"), "https://maps.apple.com/?ll=52.52190,13.41320&q=Gym%20%26%20Spa");
        assert_eq!(l("52.5219, 13.4132", "apple"), "https://maps.apple.com/?ll=52.52190,13.41320&q=52.52190,13.41320");
        assert_eq!(l("Main St 5", "apple"), "https://maps.apple.com/?address=Main%20St%205");
        assert_eq!(l("Gym (back) (52.5219, 13.4132)", "android"), "geo:52.52190,13.41320?q=52.52190,13.41320(Gym%20%20back%20)");
        assert_eq!(l("Main St 5", "android"), "geo:0,0?q=Main%20St%205");
        assert_eq!((link("Main St 5", "geo"), l("52.5219, 13.4132", "geo")), (None, "geo:52.52190,13.41320".into()));
        assert_eq!(l("Main St 5", "osm"), "https://www.openstreetmap.org/search?query=Main%20St%205");
        assert_eq!(l("x (52.5219, 13.4132)", "osm"), "https://www.openstreetmap.org/?mlat=52.52190&mlon=13.41320#map=17/52.52190/13.41320");
        assert!(link(" ", "osm").is_none());
        // What's in the address can't leave its place in the link.
        assert_eq!(l("a\"&q=b#c", "osm"), "https://www.openstreetmap.org/search?query=a%22%26q%3Db%23c");
    }
}
