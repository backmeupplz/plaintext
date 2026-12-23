//! The brand logos built into the apps (UI.md "Icons"): an item shows one when one of its websites is that brand's
//! site, or a brand's name is in its title, with no network at all. `brands/brands.json` comes from
//! `tools/brands.py` (Simple Icons, with Font Awesome Free for brands that left it; `brands/LICENSE.md`).

use plaintext_core::item::Item;
use plaintext_core::{card, site};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Deserialize, Debug)]
pub struct Brand {
    /// Simple Icons' slug, or `fa-` and Font Awesome's name.
    pub slug: String,
    pub title: String,
    /// `RRGGBB`.
    pub color: String,
    /// The path's view box, from (0, 0).
    pub w: f32,
    pub h: f32,
    /// SVG path data, filled with the nonzero rule.
    pub path: String,
    /// A logo whose own colors are what people know it by (Google's G: in one color it reads as a monogram), drawn
    /// in place of `path` on a white tile, in the same box.
    #[serde(default)]
    pub layers: Vec<Layer>,
    /// Hosts it's matched by, with every host under them; `name.*` is that name under any public suffix
    /// (`google.co.uk`).
    sites: Vec<String>,
    /// Words and phrases (lowercase, words joined by single spaces) matched anywhere in a title.
    words: Vec<String>,
}

#[derive(Deserialize, Debug)]
pub struct Layer {
    /// `RRGGBB`.
    pub color: String,
    pub path: String,
}

struct Index {
    brands: Vec<Brand>,
    sites: HashMap<String, usize>,
    /// The words, and each brand's own name (which matches only a whole title).
    words: HashMap<String, usize>,
    names: HashMap<String, usize>,
    longest: usize,
}

fn index() -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| {
        let brands: Vec<Brand> = serde_json::from_str(include_str!("../brands/brands.json")).expect("brands.json");
        let at = |f: fn(&Brand) -> Vec<String>| brands.iter().enumerate().flat_map(|(i, b)| f(b).into_iter().map(move |k| (k, i))).collect::<HashMap<_, _>>();
        let sites = at(|b| b.sites.clone());
        let words = at(|b| b.words.clone());
        let names = at(|b| vec![words_of(&b.title).join(" ")]);
        let longest = words.keys().map(|w| w.split(' ').count()).max().unwrap_or(1);
        Index { brands, sites, words, names, longest }
    })
}

/// Lowercase letters and digits, split at everything else: "@voicybot telegram" is `voicybot`, `telegram`.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

pub fn brand(slug: &str) -> Option<&'static Brand> {
    index().brands.iter().find(|b| b.slug == slug)
}

/// The logo an item shows: the first of its websites that's a brand's site (`accounts.google.com` is
/// google.com's), else the longest brand word or phrase in its title (whole words, any case), else a title that's
/// exactly a brand's name ("Slack", whose name is too common a word to match inside a title).
pub fn brand_for(title: &str, urls: &[String]) -> Option<&'static Brand> {
    let i = index();
    for (_, host, _) in urls.iter().filter_map(|u| site::parts(u)).filter(|(s, ..)| s == "https" || s == "http") {
        // From the host up to its registrable domain, never past it to a public suffix (`co.uk`).
        let top = site::site(&host);
        let mut h = host.as_str();
        loop {
            if let Some(&b) = i.sites.get(h) {
                return Some(&i.brands[b]);
            }
            match h.split_once('.') {
                Some((_, up)) if h.len() > top.len() => h = up,
                _ => break,
            }
        }
        if let Some(&b) = top.split_once('.').and_then(|(name, _)| i.sites.get(&format!("{name}.*"))) {
            return Some(&i.brands[b]);
        }
    }
    let words = words_of(title);
    for n in (1..=i.longest.min(words.len())).rev() {
        if let Some(&b) = words.windows(n).find_map(|w| i.words.get(&w.join(" "))) {
            return Some(&i.brands[b]);
        }
    }
    i.names.get(&words.join(" ")).map(|&b| &i.brands[b])
}

/// The logo of a whole item: `brand_for` its title and websites, else for a payment card its network's, where there's one
/// we may ship.
pub fn brand_of(it: &Item) -> Option<&'static Brand> {
    brand_for(&it.title, &it.urls).or_else(|| {
        let network = card::mentioned(&card::shown_type(&it.kind, &it.sections))?;
        let i = index();
        i.names.get(&words_of(network).join(" ")).map(|&b| &i.brands[b])
    })
}

/// How a brand's tile is drawn, the same in every app: the brand's color, the logo in white on dark colors and in
/// near-black on light ones. On a background it would vanish into (black brands in dark mode, white and yellow ones
/// in light mode) the tile gets a border, and black brands a lifted grey in dark mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// `0xRRGGBB`.
    pub fill: u32,
    pub glyph: u32,
    pub border: Option<u32>,
}

// UI.md's `bg`, `line` and `fg`, light and dark.
const BG: [u32; 2] = [0xfbfbf8, 0x111110];
const LINE: [u32; 2] = [0xe4e3dc, 0x3a3a36];
const INK: u32 = 0x1b1b19;
const LIFTED: u32 = 0x2a2a27;

impl Brand {
    pub fn tile(&self, dark: bool) -> Tile {
        let color = if self.layers.is_empty() { u32::from_str_radix(&self.color, 16).unwrap_or(0) } else { 0xffffff };
        let m = dark as usize;
        let fill = if dark && contrast(color, BG[1]) < 1.5 { LIFTED } else { color };
        let glyph = if luminance(fill) > 0.4 { INK } else { 0xffffff };
        let border = (contrast(fill, BG[m]) < 1.5).then_some(LINE[m]);
        Tile { fill, glyph, border }
    }
}

/// WCAG's relative luminance.
fn luminance(rgb: u32) -> f32 {
    let ch = |s: u32| {
        let c = ((rgb >> s) & 0xff) as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slug(title: &str, urls: &[&str]) -> Option<&'static str> {
        brand_for(title, &urls.iter().map(|u| u.to_string()).collect::<Vec<_>>()).map(|b| b.slug.as_str())
    }

    #[test]
    fn by_site() {
        assert_eq!(slug("Work", &["https://accounts.google.com/signin"]), Some("google"));
        assert_eq!(slug("", &["mail.google.com"]), Some("gmail"));
        assert_eq!(slug("", &["https://console.aws.amazon.com/"]), Some("fa-aws"));
        assert_eq!(slug("", &["https://www.amazon.de/ap/signin"]), Some("fa-amazon"));
        assert_eq!(slug("", &["https://aur.archlinux.org/login"]), Some("archlinux"));
        assert_eq!(slug("", &["http://github.com"]), Some("github"));
        // The first website that's a brand's, whatever the title says.
        assert_eq!(slug("Google", &["https://example.org", "https://t.me/voicybot"]), Some("telegram"));
        // Neither a lookalike, nor a public suffix, nor another scheme.
        assert_eq!(slug("", &["https://notgoogle.com", "https://google.com.evil.example"]), None);
        assert_eq!(slug("", &["https://github.io", "androidapp://com.google.android"]), None);
        // Google's sites in other countries, and Gmail's old name.
        assert_eq!(slug("", &["https://www.google.co.uk/"]), Some("google"));
        assert_eq!(slug("", &["https://accounts.google.de/signin"]), Some("google"));
        assert_eq!(slug("Mail", &["androidapp://com.google.android.gm", "https://www.google.ru"]), Some("google"));
        assert_eq!(slug("", &["googlemail.com"]), Some("gmail"));
        assert_eq!(slug("", &["https://google.evil.example", "https://mygoogle.co.uk"]), None);
        assert_eq!(slug("", &["ssh://github.com"]), None);
    }

    #[test]
    fn by_title() {
        // His items without a website.
        assert_eq!(slug("@voicybot telegram bot token", &[]), Some("telegram"));
        assert_eq!(slug("Anthropic API key", &[]), Some("anthropic"));
        assert_eq!(slug("AUR Archlinux", &[]), Some("archlinux"));
        assert_eq!(slug("audiobookshelf", &[]), Some("audiobookshelf"));
        assert_eq!(slug("Borodutch Labs Google", &[]), Some("google"));
        assert_eq!(slug("AWS root", &[]), Some("fa-aws"));
        assert_eq!(slug("Arch Linux wiki", &[]), Some("archlinux"));
        // The longest phrase wins: Google Drive, not Google.
        assert_eq!(slug("my google drive", &[]), Some("googledrive"));
        // A brand whose name is a common word: only the whole title.
        assert_eq!(slug("Slack", &[]), Some("fa-slack"));
        assert_eq!(slug("slack", &["https://example.org"]), Some("fa-slack"));
        assert_eq!(slug("Booking.com", &[]), Some("bookingdotcom"));
        // Whole words only.
        assert_eq!(slug("googlers", &[]), None);
        assert_eq!(slug("Myawsome site", &[]), None);
    }

    #[test]
    fn by_card() {
        let of = |title: &str, kind: &str, number: &str| {
            let mut it = plaintext_core::item::template("card");
            it.title = title.into();
            (it.sections[0].fields[1].value, it.sections[0].fields[2].value) = (kind.into(), number.into());
            brand_of(&it).map(|b| b.slug.as_str())
        };
        for (n, slug) in [("4242424242424242", "visa"), ("5555555555554444", "mastercard"), ("378282246310005", "americanexpress"), ("6011111111111117", "discover"), ("3056930009020004", "dinersclub"), ("3566002020360505", "jcb")] {
            assert_eq!(of("Daily", "", n), Some(slug));
        }
        assert_eq!(of("Daily", "mc", ""), Some("mastercard"));
        assert_eq!(of("Daily", "Visa Debit", ""), Some("visa"));
        // Its bank's logo first, and none for a network whose mark we may not ship.
        assert_eq!(of("Revolut", "", "4242424242424242"), Some("revolut"));
        assert_eq!(of("Daily", "", "2200000000000004"), None);
        assert_eq!(brand_of(&Item { title: "Daily".into(), ..Default::default() }).map(|b| &b.slug), None);
    }

    /// No brand inside a title made of common words: every word of the EFF list (core's passphrase words), in a
    /// sentence, matches nothing but the few brands that are nearly always meant.
    #[test]
    fn no_common_words() {
        let brand_words = ["google", "xbox", "yahoo", "facebook", "twitter", "twitch", "dropbox", "ebay", "yelp"];
        for w in include_str!("../../core/src/eff_words.txt").lines() {
            let found = slug(&format!("notes about the {w} we had"), &[]);
            assert!(found.is_none() || brand_words.contains(&w), "'{w}' matched {found:?}");
        }
        for t in ["Slack channel notes", "Signal strength", "Box of stuff", "Medium rare", "Apple pie recipe", "Zoom lens", "Linear algebra", "Ghost story", "Wise words", "Visa application", "Steam boiler", "Chase account", "Paperless billing", "Room B2", "Claude Martin bank"] {
            assert_eq!(slug(t, &[]), None, "{t}");
        }
    }

    #[test]
    fn tiles_stand_out() {
        let i = index();
        assert!(i.brands.len() > 200);
        for b in &i.brands {
            assert!(brand(&b.slug).is_some_and(|f| std::ptr::eq(f, b)));
            assert!(b.w > 0.0 && b.h > 0.0 && b.path.starts_with(['M', 'm']), "{}", b.slug);
            for dark in [false, true] {
                let t = b.tile(dark);
                assert!(contrast(t.glyph, t.fill) >= 2.3, "{} glyph, dark {dark}", b.slug);
                assert!(t.border.is_some() || contrast(t.fill, BG[dark as usize]) >= 1.5, "{} edge, dark {dark}", b.slug);
            }
        }
        // Black brands are lifted in dark mode, yellow ones get a border and a dark logo in light mode.
        let anthropic = brand("anthropic").unwrap().tile(true);
        assert_eq!((anthropic.fill, anthropic.glyph), (LIFTED, 0xffffff));
        let snap = brand("snapchat").unwrap().tile(false);
        assert_eq!((snap.glyph, snap.border), (INK, Some(LINE[0])));
        assert_eq!(brand("telegram").unwrap().tile(false), Tile { fill: 0x26a5e4, glyph: 0xffffff, border: None });
        // Google's G in its own colors, on white: bordered in light mode only.
        let google = brand("google").unwrap();
        assert_eq!(google.layers.len(), 4);
        assert_eq!(google.tile(false), Tile { fill: 0xffffff, glyph: INK, border: Some(LINE[0]) });
        assert_eq!(google.tile(true).border, None);
    }
}
