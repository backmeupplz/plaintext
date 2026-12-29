//! A payment card's network (Visa, Mastercard, …), told from its number, here only and never looked up. The number says
//! nothing about credit or debit, so neither does this (DESIGN "Payment cards").

use crate::item::{Field, Item, SECRET_KINDS, Section};

/// The networks' published ranges, by a number's first six digits (ISO/IEC 7812; the networks' own range tables, and
/// what payment processors publish for RuPay, Elo, Troy, Verve and Hiper). Some overlap, and the first that has a
/// number wins, so the narrower come before what they're cut from.
const RANGES: &[(&str, u32, u32)] = &[
    // Inside Discover's 65 and Maestro's 50 (and 60, which nobody has whole). Its 353 and 356 are JCB's too, whose they stay.
    ("RuPay", 508227, 508227),
    ("RuPay", 508500, 508999),
    ("RuPay", 603741, 603741),
    ("RuPay", 606985, 607984),
    ("RuPay", 608001, 608500),
    ("RuPay", 652150, 653149),
    ("RuPay", 817200, 829999),
    // Inside Visa's, Maestro's, UnionPay's and Discover's.
    ("Elo", 401178, 401179),
    ("Elo", 431274, 431274),
    ("Elo", 438935, 438935),
    ("Elo", 451416, 451416),
    ("Elo", 457393, 457393),
    ("Elo", 457631, 457632),
    ("Elo", 504175, 504175),
    ("Elo", 506699, 506778),
    ("Elo", 509000, 509999),
    ("Elo", 627780, 627780),
    ("Elo", 636297, 636297),
    ("Elo", 636368, 636368),
    ("Elo", 650031, 650033),
    ("Elo", 650035, 650051),
    ("Elo", 650057, 650081),
    ("Elo", 650405, 650439),
    ("Elo", 650485, 650538),
    ("Elo", 650541, 650598),
    ("Elo", 650700, 650718),
    ("Elo", 650720, 650727),
    ("Elo", 650901, 650978),
    ("Elo", 651652, 651704),
    ("Elo", 655000, 655019),
    ("Elo", 655021, 655058),
    ("Verve", 506099, 506198),
    ("Verve", 507865, 507964),
    ("Verve", 650002, 650027),
    ("Troy", 650052, 650052),
    ("Troy", 650082, 650083),
    ("Troy", 650092, 650092),
    ("Troy", 650161, 650161),
    ("Troy", 650170, 650170),
    ("Troy", 650173, 650173),
    ("Troy", 650175, 650175),
    ("Troy", 650268, 650268),
    ("Troy", 650271, 650271),
    ("Troy", 650273, 650274),
    ("Troy", 650456, 650457),
    ("Troy", 650836, 650836),
    ("Troy", 650846, 650850),
    ("Troy", 650987, 650987),
    ("Troy", 650990, 650990),
    ("Troy", 654997, 654997),
    ("Troy", 657366, 657366),
    ("Troy", 657998, 657998),
    ("Troy", 658758, 658758),
    ("Troy", 658767, 658768),
    ("Troy", 979200, 979299),
    ("Hipercard", 606282, 606282),
    ("Hiper", 637095, 637095),
    ("Hiper", 637568, 637568),
    ("Hiper", 637599, 637599),
    ("Hiper", 637609, 637609),
    ("Hiper", 637612, 637612),
    ("Dankort", 501900, 501999),
    ("Maestro", 493698, 493698),
    ("Visa", 400000, 499999),
    ("Mastercard", 222100, 272099),
    ("Mastercard", 510000, 559999),
    ("Mir", 220000, 220499),
    ("American Express", 340000, 349999),
    ("American Express", 370000, 379999),
    ("Diners Club", 300000, 305999),
    ("Diners Club", 309500, 309599),
    ("Diners Club", 360000, 369999),
    ("Diners Club", 380000, 399999),
    ("JCB", 352800, 358999),
    ("JCB", 180000, 180099),
    ("JCB", 213100, 213199),
    ("Discover", 601100, 601199),
    ("Discover", 644000, 659999),
    // All of 62: 622126-622925 work on Discover's network too, and are UnionPay's. Maestro's old rule, "50 and 56 to 69",
    // takes it in as well, along with most of the above, so Maestro has only what's left of it.
    ("UnionPay", 620000, 629999),
    ("UnionPay", 810000, 817199),
    ("Maestro", 500000, 508999),
    ("Maestro", 560000, 589999),
    ("Maestro", 630000, 639999),
    ("Maestro", 670000, 679999),
];

/// How a network is written, in item types and in the menus of websites: its name first, then other names it goes by,
/// which count inside a longer text too ("Visa Classic"), then the short codes, which count only by themselves.
/// `extension/lib/fields.js` has the same ones (`NETWORKS`), for the browser's menus.
const SPELLINGS: &[(&str, &[&str], &[&str])] = &[
    ("Visa", &["visa"], &["vi", "vs"]),
    ("Mastercard", &["mastercard", "master card"], &["mc", "master"]),
    ("Maestro", &["maestro"], &[]),
    ("American Express", &["american express", "americanexpress", "amex"], &["ax", "ae", "amx"]),
    ("RuPay", &["rupay"], &["ru"]),
    ("Discover", &["discover"], &["di", "ds", "disc"]),
    ("Diners Club", &["diners club", "dinersclub", "diners"], &["dc", "din", "dn"]),
    ("JCB", &["jcb"], &["jc"]),
    ("UnionPay", &["unionpay", "union pay", "银联", "銀聯"], &["up", "cup"]),
    ("Mir", &["mir", "мир"], &[]),
    ("Elo", &["elo"], &[]),
    ("Verve", &["verve"], &[]),
    ("Troy", &["troy"], &[]),
    ("Hipercard", &["hipercard"], &[]),
    ("Hiper", &["hiper"], &[]),
    ("Dankort", &["dankort"], &[]),
];

/// In `Field::extra` of a card's Type: the network its number put there, so the number may put another. A type whose
/// value isn't this is somebody's own word, and stays.
pub const FROM_NUMBER: &str = "from_number";

/// A card number's digits, without its spaces, dots and dashes. None for anything else ("•••• 4242").
fn digits(number: &str) -> Option<String> {
    let digits: String = number.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '.')).collect();
    (matches!(digits.len(), 1..=19) && digits.bytes().all(|c| c.is_ascii_digit())).then_some(digits)
}

/// The network of a card number, typed whole or in part: None while its first digits could still be more than one's, for
/// a range nobody published, and for anything but the digits of one number.
pub fn network(number: &str) -> Option<&'static str> {
    let digits = digits(number)?;
    let six = &digits[..digits.len().min(6)];
    // Every number that starts like this one is from `lo` to `hi`.
    let (lo, hi): (u32, u32) = (format!("{six:0<6}").parse().ok()?, format!("{six:9<6}").parse().ok()?);
    let (name, a, b) = RANGES.iter().find(|(_, a, b)| lo <= *b && *a <= hi)?;
    (*a <= lo && hi <= *b).then_some(name)
}

/// Lower case, with one space between words.
fn words(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The network whose name or code `text` is, whatever its case and punctuation ("mc", "AMERICAN_EXPRESS").
pub fn named(text: &str) -> Option<&'static str> {
    let w = words(text);
    SPELLINGS.iter().find(|(_, names, codes)| names.contains(&w.as_str()) || codes.contains(&w.as_str())).map(|s| s.0)
}

/// `named`, or the one network a longer text names ("Visa Classic"). None when it names two.
pub fn mentioned(text: &str) -> Option<&'static str> {
    let w = format!(" {} ", words(text));
    let mut all = SPELLINGS.iter().filter(|(_, names, _)| names.iter().any(|n| w.contains(&format!(" {n} ")))).map(|s| s.0);
    named(text).or(match (all.next(), all.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    })
}

/// Which of a website menu's `options`, as shown, is the card type `kind`: the one that says just that, else the one for
/// its network, by any of its names. None when several are ("Visa credit", "Visa debit"), as a number can't tell which.
pub fn option(kind: &str, options: &[String]) -> Option<usize> {
    if let Some(i) = options.iter().position(|o| o.trim().to_lowercase() == kind.trim().to_lowercase()) {
        return Some(i);
    }
    let network = mentioned(kind)?;
    options.iter().position(|o| named(o) == Some(network)).or_else(|| {
        let mut hits = options.iter().enumerate().filter(|(_, o)| mentioned(o) == Some(network)).map(|(i, _)| i);
        hits.next().filter(|_| hits.next().is_none())
    })
}

/// The section and place of the field of type `kind`, or one with one of `labels` whose type isn't in `never`: the first
/// that holds something, else the first.
fn find(sections: &[Section], kind: &str, labels: &[&str], never: &[&str]) -> Option<(usize, usize)> {
    let is = |f: &Field| f.kind == kind || !never.contains(&f.kind.as_str()) && labels.contains(&words(&f.label).as_str());
    let all = || sections.iter().enumerate().flat_map(|(s, x)| x.fields.iter().enumerate().map(move |(i, f)| ((s, i), f))).filter(|(_, f)| is(f));
    all().find(|(_, f)| !f.value.trim().is_empty()).or_else(|| all().next()).map(|(at, _)| at)
}

fn number_at(sections: &[Section]) -> Option<(usize, usize)> {
    find(sections, "card_number", &["number", "card number"], &[])
}

fn type_at(sections: &[Section]) -> Option<(usize, usize)> {
    find(sections, "card_type", &["type", "card type", "brand"], SECRET_KINDS)
}

/// A card's number, as it's written, or "".
pub fn number(it: &Item) -> &str {
    number_at(&it.sections).filter(|_| it.kind == "card").map_or("", |(s, i)| &it.sections[s].fields[i].value)
}

/// Whether the number may say what this Type is: it's empty, or the number said it before.
fn follows(f: &Field) -> bool {
    f.value.trim().is_empty() || f.extra.get(FROM_NUMBER).and_then(|v| v.as_str()) == Some(f.value.as_str())
}

/// What to show as the type of an item's card: what its Type says, else its number's network, or "" when nothing tells.
/// For any other kind, "".
pub fn shown_type(kind: &str, sections: &[Section]) -> String {
    if kind != "card" {
        return String::new();
    }
    let own = type_at(sections).map(|(s, i)| &sections[s].fields[i]);
    if let Some(f) = own.filter(|f| !follows(f)) {
        return f.value.trim().into();
    }
    match number_at(sections).and_then(|(s, i)| digits(&sections[s].fields[i].value)) {
        Some(number) if number.len() >= 12 => network(&number).unwrap_or_default().into(),
        // Half a number, a card's last four digits, or none, as in a share that leaves it out: what it said when it was whole.
        _ => own.map_or(String::new(), |f| f.value.trim().into()),
    }
}

/// Whether `f`, a field of the card `it`, only says what the card's number says too.
pub fn told(it: &Item, f: &Field) -> bool {
    it.kind == "card" && f.extra.contains_key(FROM_NUMBER) && follows(f) && network(number(it)) == Some(f.value.as_str())
}

/// An item's sections as they're shown: a card's Type says its number's network where nothing else is (`shown_type`), in a
/// field of its own before the number when it has none; and `signin::tidy`. Only to show, never to save.
pub fn shown_sections(kind: &str, sections: &[Section]) -> Vec<Section> {
    let mut out = sections.to_vec();
    crate::signin::tidy(&mut out);
    let shown = shown_type(kind, sections);
    match (type_at(sections), number_at(sections)) {
        _ if kind != "card" => {}
        (Some((s, i)), _) if follows(&out[s].fields[i]) => out[s].fields[i].value = shown,
        // Not beside a hidden field called Type, whose name `pt://…/Type` means.
        (None, Some((s, i))) if !shown.is_empty() && !sections.iter().flat_map(|s| &s.fields).any(|f| words(&f.label) == "type") => out[s].fields.insert(i, Field { label: "Type".into(), kind: "card_type".into(), value: shown, ..Default::default() }),
        _ => {}
    }
    out
}

/// After a card's number changed: its network goes into the Type, unless that's somebody's own word. A number of no known
/// network takes out what an earlier one put there. Up to four digits may be all a card's owner keeps of it, its last
/// four, so they say nothing yet.
pub fn fill_type(kind: &str, sections: &mut [Section]) {
    let Some((s, i)) = type_at(sections).filter(|&(s, i)| kind == "card" && follows(&sections[s].fields[i])) else { return };
    let found = number_at(sections).and_then(|(s, i)| digits(&sections[s].fields[i].value)).filter(|d| d.len() > 4).and_then(|d| network(&d)).unwrap_or_default();
    let f = &mut sections[s].fields[i];
    f.value = found.into();
    f.extra.remove(FROM_NUMBER);
    if !found.is_empty() {
        f.extra.insert(FROM_NUMBER.into(), found.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(kind: &str, number: &str) -> Item {
        let mut it = crate::item::template("card");
        it.sections[0].fields[1].value = kind.into();
        it.sections[0].fields[2].value = number.into();
        it
    }
    fn typed(it: &mut Item, number: &str) -> String {
        it.sections[0].fields[2].value = number.into();
        fill_type(&it.kind, &mut it.sections);
        it.sections[0].fields[1].value.clone()
    }

    /// The networks' and processors' test numbers.
    #[test]
    fn test_numbers() {
        for (name, numbers) in [
            ("Visa", &["4242 4242 4242 4242", "4111-1111-1111-1111", "4000056655665556", "4222222222222"][..]),
            ("Mastercard", &["5555555555554444", "5105105105105100", "2223003122003222", "2720990000000007", "2221000000000009"]),
            ("Maestro", &["6759649826438453", "6771798021000008", "6304000000000000", "5018000000000009", "5000550000000029", "560000227571480302"]),
            ("American Express", &["3782 822463 10005", "371449635398431", "341111111111111"]),
            ("RuPay", &["6521511111111117", "6074819900004939", "6080010000000000", "5085000000000000", "8200000000000000", "6531490000000000"]),
            ("Discover", &["6011111111111117", "6011000990139424", "6445644564456445", "6500000000000002"]),
            ("Diners Club", &["3056930009020004", "36227206271667", "38520000023237", "30950000000000"]),
            ("JCB", &["3566002020360505", "3530111333300000", "3528000000000007", "3589999999999999"]),
            ("UnionPay", &["6200000000000005", "6205500000000000004", "6221260000000000", "6229250000000000", "8171999927660000"]),
            ("Mir", &["2200000000000004", "2204 9999 9999 9999"]),
            ("Elo", &["6362970000457013", "4011780000000000", "5066991111111118", "6550000000000001"]),
            ("Verve", &["5060990580000217499"]),
            ("Troy", &["9792000000000001"]),
            ("Hipercard", &["6062821086773091"]),
            ("Hiper", &["6370950000000005"]),
            ("Dankort", &["5019717010103742"]),
        ] {
            for n in numbers {
                assert_eq!(network(n), Some(name), "{n}");
            }
            assert_eq!(named(name), Some(name));
        }
    }

    #[test]
    fn overlaps_and_edges() {
        for (n, name) in [
            // RuPay in Discover's 65, and either side of it.
            ("652149", Some("Discover")), ("652150", Some("RuPay")), ("653149", Some("RuPay")), ("653150", Some("Discover")),
            // RuPay in Maestro's 50, and after UnionPay's 81.
            ("508499", Some("Maestro")), ("508500", Some("RuPay")), ("817199", Some("UnionPay")), ("817200", Some("RuPay")),
            // UnionPay in Maestro's old 56 to 69, and with Discover's name on 622126 to 622925.
            ("619999", None), ("622126", Some("UnionPay")), ("629999", Some("UnionPay")), ("630000", Some("Maestro")),
            // Mir and Mastercard, next to each other in 22.
            ("220499", Some("Mir")), ("220500", None), ("222099", None), ("222100", Some("Mastercard")), ("272099", Some("Mastercard")), ("272100", None),
            ("352799", None), ("352800", Some("JCB")), ("358999", Some("JCB")), ("359000", None),
            ("643999", None), ("644000", Some("Discover")), ("601200", None),
            ("306000", None), ("310000", None), ("100000", None), ("999999", None),
        ] {
            assert_eq!(network(n), name, "{n}");
        }
    }

    /// Never a name that the next digit could take back.
    #[test]
    fn part_typed() {
        for (n, name) in [
            ("", None), ("5", None), ("51", Some("Mastercard")), ("50", None), ("3", None), ("34", Some("American Express")), ("30", None), ("300", Some("Diners Club")),
            ("6", None), ("60", None), ("601", None), ("6011", Some("Discover")), ("62", None), ("620", Some("UnionPay")), ("65", None), ("6521", None), ("65215", Some("RuPay")), ("651", None),
            ("2", None), ("22", None), ("220", None), ("2200", Some("Mir")), ("222", None), ("23", Some("Mastercard")), ("35", None), ("353", Some("JCB")), ("4", None), ("41", Some("Visa")),
        ] {
            assert_eq!(network(n), name, "{n}");
        }
        for (_, a, b) in RANGES {
            for n in [a, b] {
                let whole = network(&n.to_string());
                for k in 1..6 {
                    let part = network(&n.to_string()[..k]);
                    assert!(part.is_none() || part == whole, "{n} at {k}: {part:?}, then {whole:?}");
                }
            }
        }
    }

    #[test]
    fn not_a_number() {
        for n in ["•••• 4242", "XXXX XXXX XXXX 4242", "4111 1111 1111 1111 exp 12/29", "none", "４１１１", "41111111111111111111", "-"] {
            assert_eq!(network(n), None, "{n}");
        }
    }

    #[test]
    fn typing_fills_the_type() {
        let mut it = card("", "");
        assert_eq!(typed(&mut it, "5"), "");
        assert_eq!(typed(&mut it, "5555"), "", "it may be the last four digits");
        assert_eq!(typed(&mut it, "5555 5"), "Mastercard");
        assert_eq!(typed(&mut it, "37828"), "American Express", "it goes on following the number");
        assert_eq!(typed(&mut it, "99"), "");
        assert_eq!(it, card("", "99"), "with nothing left behind");
        // Saved and opened again, and in another app that keeps what it doesn't know.
        typed(&mut it, "4242424242424242");
        let mut it: Item = serde_json::from_str(&serde_json::to_string(&it).unwrap()).unwrap();
        assert_eq!(typed(&mut it, "5555555555554444"), "Mastercard");
        // Changed by hand, it stays, whatever the number turns into.
        it.sections[0].fields[1].value = "Company card".into();
        assert_eq!((typed(&mut it, "4242424242424242"), typed(&mut it, "")), ("Company card".into(), "Company card".into()));
        // So does one typed or imported before the number, the very name of another network's too.
        for own in ["Visa", "mc", "Visa Debit"] {
            assert_eq!(typed(&mut card(own, ""), "5555555555554444"), own);
            assert_eq!(typed(&mut card(own, "4242424242424242"), "5555555555554444"), own);
        }
        // Only a card's.
        let mut bank = Item { kind: "bank".into(), ..card("", "") };
        assert_eq!(typed(&mut bank, "4242424242424242"), "");
    }

    #[test]
    fn shown_without_saving() {
        let shown = |it: &Item| shown_type(&it.kind, &it.sections);
        let it = card("", "4242424242424242");
        assert_eq!(shown(&it), "Visa");
        assert_eq!(shown_sections("card", &it.sections)[0].fields[1].value, "Visa");
        assert_eq!(it.subtitle(), "Visa •••• 4242");
        assert_eq!(shown(&card("visa", "5555555555554444")), "visa", "what somebody said, as they said it");
        assert_eq!(card("visa", "5555555555554444").subtitle(), "Visa •••• 4444");
        assert_eq!(card("Company card", "5555555555554444").subtitle(), "Company card •••• 4444");
        assert_eq!(card("", "9999999999999999").subtitle(), "•••• 9999");
        // The last four digits alone are no number.
        assert_eq!((shown(&card("", "4242")), card("", "4242").subtitle()), (String::new(), "•••• 4242".into()));
        // An app from before this changed the number and left the Type as it was.
        let mut old = card("", "");
        typed(&mut old, "4242424242424242");
        old.sections[0].fields[2].value = "5555555555554444".into();
        assert_eq!((shown(&old), old.subtitle()), ("Mastercard".into(), "Mastercard •••• 4444".into()));
        // Without its number (a share can leave it out), or with a masked one, what the number said is still there.
        for left in ["", "•••• 4242", "4242"] {
            let mut part = card("", "");
            typed(&mut part, "4242424242424242");
            part.sections[0].fields[2].value = left.into();
            assert_eq!((shown(&part), shown_sections("card", &part.sections)), ("Visa".into(), part.sections.clone()), "{left}");
            part.sections[0].fields.remove(2);
            assert_eq!(shown_sections("card", &part.sections), part.sections);
        }
        // A card without a Type gets one to show, before its number.
        let mut it = card("", "4242424242424242");
        it.sections[0].fields.remove(1);
        let s = shown_sections("card", &it.sections);
        assert_eq!(s[0].fields.iter().map(|f| f.label.as_str()).take(3).collect::<Vec<_>>(), ["Cardholder name", "Type", "Number"]);
        assert_eq!((s[0].fields[1].value.as_str(), s[0].fields.len()), ("Visa", it.sections[0].fields.len() + 1));
        // Nothing for another kind, or a number that doesn't tell.
        assert_eq!(shown_sections("card", &card("", "99").sections), card("", "99").sections);
        assert_eq!(shown_sections("bank", &card("", "4242424242424242").sections), card("", "4242424242424242").sections);
    }

    /// The whole number is never a list row's second line, whatever its field is called.
    #[test]
    fn never_in_a_list() {
        for kind in ["card", "Club card"] {
            let field = Field { label: "Card no.".into(), kind: "card_number".into(), value: "4242424242424242".into(), ..Default::default() };
            let it = Item { kind: kind.into(), sections: vec![Section { title: String::new(), fields: vec![field] }], ..Default::default() };
            assert!(!it.subtitle().contains("42424242"), "{}", it.subtitle());
        }
        assert_eq!(card("4242 4242 4242 4242", "4242424242424242").subtitle(), "•••• 4242", "nor one in the wrong field");
        // Nor a hidden field that's called like one.
        let mut it = card("", "4242424242424242");
        it.sections[0].fields[1] = Field { label: "Brand".into(), kind: "concealed".into(), value: "s3cret".into(), ..Default::default() };
        assert_eq!(it.subtitle(), "Visa •••• 4242");
        assert!(!it.matches("s3cret"));
        it.sections[0].fields[1].label = "Type".into();
        assert_eq!(shown_sections("card", &it.sections), it.sections);
        let only = Field { label: "Type".into(), kind: "card_type".into(), value: "4242 4242 4242 4242".into(), ..Default::default() };
        assert_eq!(Item { sections: vec![Section { title: String::new(), fields: vec![only] }], kind: "card".into(), ..Default::default() }.subtitle(), "");
    }

    #[test]
    fn menus() {
        fn pick(kind: &str, options: &[&'static str]) -> Option<&'static str> {
            option(kind, &options.iter().map(|o| o.to_string()).collect::<Vec<_>>()).map(|i| options[i])
        }
        let shop = ["Select…", "AMEX", "Diners", "MasterCard", "VISA", "Visa Electron", "China UnionPay", "Ru-Pay"];
        assert_eq!(pick("Visa", &shop), Some("VISA"));
        assert_eq!(pick("visa electron", &shop), Some("Visa Electron"));
        assert_eq!(pick("Mastercard", &shop), Some("MasterCard"));
        assert_eq!(pick("American Express", &shop), Some("AMEX"));
        assert_eq!(pick("Diners Club", &shop), Some("Diners"));
        assert_eq!(pick("UnionPay", &shop), Some("China UnionPay"));
        assert_eq!(pick("Chase Visa Signature", &shop), Some("VISA"));
        assert_eq!(pick("JCB", &shop), None);
        assert_eq!(pick("", &shop), None);
        assert_eq!(pick("mc", &["VI", "MC", "AX"]), Some("MC"));
        assert_eq!(pick("Visa", &["Visa credit", "Visa debit", "Mastercard"]), None, "credit or debit is the person's to say");
        assert_eq!(pick("Visa", &["Visa / Mastercard", "American Express"]), None);
        assert_eq!(pick("Discover", &["Discover more ways to pay", "Visa"]), Some("Discover more ways to pay"));
    }
}
