//! Addresses: what a text of several lines says, the separate fields a payment card keeps one in (DESIGN "Payment cards"),
//! and what countries and states go by, for a website's menus. `extension/lib/fields.js` reads and matches them the same.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::item::{Field, KINDS, Section};

/// The section of a card with its address's fields (`KINDS`).
pub const SECTION: &str = "Billing address";

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Address {
    pub street: String,
    /// All of it, for a box that takes it whole.
    pub full: String,
    pub line2: String,
    pub city: String,
    pub state: String,
    pub postal: String,
    pub country: String,
}

/// `fields.js`'s `address`: the street, the whole address, and, when the item keeps no city or postcode of its own
/// (`separate`), what a later line that reads as a town gives, or else `read` (see there).
pub fn parse(text: &str, separate: bool) -> Address {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.len() < 2 {
        let one = !separate && text.contains(',');
        let out = Address {
            street: if one { text.split(',').next().unwrap_or_default().trim().to_string() } else { text.trim().to_string() },
            full: if one { text.trim().to_string() } else { String::new() },
            ..Default::default()
        };
        return if one { or_read(out, text) } else { out };
    }
    let mut out = Address { street: lines[0].to_string(), full: lines.join("\n"), ..Default::default() };
    let last = lines.len() - 1;
    let at = if lines[last].chars().any(|c| c.is_ascii_digit()) { last } else { last - 1 };
    let towns = lines.iter().skip(1).filter(|l| town(l).is_some()).count();
    if separate || towns > 1 {
        return out;
    }
    let Some((city, state, postal)) = (if at < 1 { None } else { town(lines[at]) }) else { return or_read(out, text) };
    out.city = city;
    out.state = state;
    out.postal = postal;
    out.line2 = lines[1..at].join(", ");
    out.country = if at < last { lines[last].to_string() } else { String::new() };
    out
}

/// What `read` tells of `text` when it finds a town there, else `out`.
fn or_read(out: Address, text: &str) -> Address {
    let a = read(text);
    if a.city.is_empty() { out } else { Address { full: out.full, ..a } }
}

/// A postcode with letters, whole: Canada's ("V6B 1A1") or the United Kingdom's ("SW1A 2AA").
fn lettered(s: &str) -> bool {
    let shape: String = s.chars().map(|c| if c.is_ascii_digit() { '9' } else if c.is_ascii_uppercase() { 'A' } else { c }).collect();
    let Some(at) = shape.len().checked_sub(3).filter(|at| shape.is_char_boundary(*at)) else { return false };
    let (out, inward) = shape.split_at(at);
    let out = out.strip_suffix(' ').unwrap_or(out);
    (out == "A9A" && inward == "9A9") || (inward == "9AA" && ["A9", "A99", "A9A", "AA9", "AA99", "AA9A"].contains(&out))
}

/// `fields.js`'s `town`: "Springfield, IL 62701", "Springfield, 62701-1234", "10115 Berlin", "D-10115 Berlin",
/// "1015 CJ Amsterdam", "Vancouver, BC V6B 1A1" or "London SW1A 2AA" → (city, state, postcode), else None.
fn town(l: &str) -> Option<(String, String, String)> {
    let digit = |c: char| c.is_ascii_digit();
    // City[,] [state] postcode, the postcode with letters in it.
    let gaps: Vec<usize> = l.char_indices().filter(|(_, c)| *c == ' ').map(|(i, _)| i).collect();
    for at in gaps.iter().rev().take(2).rev() {
        let (before, postal) = (l[..*at].trim_end(), &l[at + 1..]);
        if !lettered(postal) || before.contains(digit) {
            continue;
        }
        let (city, state) = match before.split_once(',') {
            Some((c, s)) => (c, s.trim()),
            None => before.rsplit_once(' ').filter(|(_, s)| s.len() == 2 && s.chars().all(|c| c.is_ascii_uppercase())).unwrap_or((before, "")),
        };
        if !city.trim().is_empty() && !state.contains(',') {
            return Some((city.trim().into(), state.into(), postal.into()));
        }
    }
    // City, [state] postcode.
    if let Some((city, rest)) = l.split_once(',') {
        let rest = rest.trim_start();
        let at = rest.find(digit);
        if !city.is_empty() && !city.contains(digit) && let Some(at) = at {
            let (state, postal) = rest.split_at(at);
            let state_ok = state.is_empty() || (state.ends_with(char::is_whitespace) && !state.trim().is_empty() && !state.contains(','));
            let p: Vec<char> = postal.chars().collect();
            let postal_ok = (4..=10).contains(&p.len()) && p[p.len() - 1].is_ascii_digit() && p.iter().all(|c| c.is_ascii_digit() || *c == ' ' || *c == '-');
            if state_ok && postal_ok {
                return Some((city.trim().to_string(), state.trim().to_string(), postal.to_string()));
            }
        }
    }
    // [A-] postcode city: "1015 CJ" or four or five digits.
    let s = match l.split_once('-') {
        Some((p, rest)) if (1..=2).contains(&p.len()) && p.chars().all(|c| c.is_ascii_uppercase()) => rest,
        _ => l,
    };
    let n = s.chars().take_while(|c| c.is_ascii_digit()).count();
    let city_of = |rest: &str| -> Option<String> {
        let t = rest.trim_start();
        (t.len() < rest.len() && !t.is_empty() && !t.contains(digit) && !t.contains(',')).then(|| t.to_string())
    };
    let b = s.as_bytes();
    let mut found = None;
    if n == 4 {
        let letters = if b.get(4) == Some(&b' ') { 5 } else { 4 };
        if b.len() >= letters + 2 && b[letters..letters + 2].iter().all(u8::is_ascii_uppercase) {
            found = city_of(&s[letters + 2..]).map(|c| (s[..letters + 2].to_string(), c));
        }
    }
    if found.is_none() && (n == 4 || n == 5) {
        found = city_of(&s[n..]).map(|c| (s[..n].to_string(), c));
    }
    let (postal, city) = found?;
    let city = city.trim().to_string();
    // "1200 Market Street" is a street with its number, not a postcode and a town.
    let end = city.to_lowercase();
    let end = end.strip_suffix('.').unwrap_or(&end);
    let last = end.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or_default();
    let streets = ["st", "street", "ave", "avenue", "rd", "road", "blvd", "boulevard", "pkwy", "parkway", "dr", "drive", "ln", "lane", "way", "hwy", "highway", "broadway"];
    if streets.contains(&last) {
        return None;
    }
    Some((city, String::new(), postal))
}

/// The parts of an address typed or imported as one text, on one line or several. Where no town can be told, all of it
/// is the street: nothing is lost, and its owner moves the rest.
pub fn read(text: &str) -> Address {
    let p: Vec<&str> = text.split([',', '\n']).map(str::trim).filter(|s| !s.is_empty()).collect();
    // "City, state, postcode", "City, state postcode", then the town in one part; after it, at most a country.
    for n in [3, 2, 1] {
        for i in 1..p.len() {
            let rest = &p[(i + n).min(p.len())..];
            if i + n > p.len() || rest.len() > 1 || rest.iter().any(|c| c.contains(|c: char| c.is_ascii_digit())) {
                continue;
            }
            let (found, short) = match n {
                3 => (town(&format!("{}, {} {}", p[i], p[i + 1], p[i + 2])), p[i + 1].len() <= 3 || state(p[i + 1]).is_some()),
                2 => (town(&format!("{}, {}", p[i], p[i + 1])), true),
                _ => (town(p[i]), true),
            };
            if let Some((city, state, postal)) = found.filter(|_| short) {
                // "D-10115 Berlin" says its country before the postcode.
                let letters = p[i].split_once('-').filter(|(_, after)| n == 1 && after.starts_with(&postal)).map_or("", |(l, _)| match l {
                    "A" => "Austria",
                    "B" => "Belgium",
                    "D" => "Germany",
                    "E" => "Spain",
                    "F" => "France",
                    "I" => "Italy",
                    "L" => "Luxembourg",
                    l => l,
                });
                let country = rest.first().copied().unwrap_or(letters).to_string();
                return Address { street: p[0].into(), line2: p[1..i].join(", "), city, state, postal, country, ..Default::default() };
            }
        }
    }
    Address { street: p.join(", "), ..Default::default() }
}

/// `a` in the fields a card keeps its billing address in, under `title`.
pub fn section(title: &str, a: &Address) -> Section {
    let labels = KINDS.iter().filter(|k| k.0 == "card").flat_map(|k| k.2).filter(|f| f.0 == SECTION);
    let values = [&a.street, &a.line2, &a.city, &a.state, &a.postal, &a.country];
    let fields = labels.zip(values).map(|((_, label, kind), v)| Field { label: (*label).into(), kind: (*kind).into(), value: v.clone(), ..Default::default() }).collect();
    Section { title: title.into(), fields }
}

/// The sections of the card in an editor, as it opens and after *Add field* there: an address in one field becomes its
/// separate ones, in a section of their own after the one it was in. Other kinds keep theirs in one.
pub fn split(kind: &str, sections: &mut Vec<Section>) {
    let mut s = 0;
    while kind == "card" && s < sections.len() {
        let here = &sections[s];
        // Beside a city or a postcode of its own, one is the street already.
        let parted = here.fields.iter().any(|f| !f.value.trim().is_empty() && ["city", "town", "postal code", "zip", "zip code", "postcode"].contains(&f.label.to_lowercase().as_str()));
        let Some(i) = here.fields.iter().position(|f| f.kind == "address" && !(parted && !f.value.trim().is_empty())) else {
            s += 1;
            continue;
        };
        let f = sections[s].fields.remove(i);
        let emptied = sections[s].fields.is_empty();
        let here = &sections[s].title;
        let title = if !f.label.is_empty() && !f.label.eq_ignore_ascii_case("address") {
            if emptied && !here.is_empty() && !here.eq_ignore_ascii_case(&f.label) { format!("{here}: {}", f.label) } else { f.label }
        } else if emptied && !sections[s].title.is_empty() {
            sections[s].title.clone()
        } else if sections.iter().any(|x| x.title == SECTION) {
            "Address".into()
        } else {
            SECTION.into()
        };
        let mut own = section(&title, &read(&f.value));
        own.fields[0].extra = f.extra;
        sections.insert(s + 1, own);
        if emptied {
            sections.remove(s);
        }
    }
}

/// ISO 3166-1's countries: code and English name (CLDR's).
const COUNTRIES: &str = "\
    AD Andorra|AE United Arab Emirates|AF Afghanistan|AG Antigua & Barbuda|AI Anguilla|AL Albania|AM Armenia|AO Angola|AQ Antarctica|AR Argentina|\
    AS American Samoa|AT Austria|AU Australia|AW Aruba|AX Åland Islands|AZ Azerbaijan|BA Bosnia & Herzegovina|BB Barbados|BD Bangladesh|BE Belgium|\
    BF Burkina Faso|BG Bulgaria|BH Bahrain|BI Burundi|BJ Benin|BL St. Barthélemy|BM Bermuda|BN Brunei|BO Bolivia|BQ Caribbean Netherlands|BR Brazil|\
    BS Bahamas|BT Bhutan|BV Bouvet Island|BW Botswana|BY Belarus|BZ Belize|CA Canada|CC Cocos (Keeling) Islands|CD Congo - Kinshasa|\
    CF Central African Republic|CG Congo - Brazzaville|CH Switzerland|CI Côte d’Ivoire|CK Cook Islands|CL Chile|CM Cameroon|CN China|CO Colombia|\
    CR Costa Rica|CU Cuba|CV Cape Verde|CW Curaçao|CX Christmas Island|CY Cyprus|CZ Czechia|DE Germany|DJ Djibouti|DK Denmark|DM Dominica|\
    DO Dominican Republic|DZ Algeria|EC Ecuador|EE Estonia|EG Egypt|EH Western Sahara|ER Eritrea|ES Spain|ET Ethiopia|FI Finland|FJ Fiji|\
    FK Falkland Islands|FM Micronesia|FO Faroe Islands|FR France|GA Gabon|GB United Kingdom|GD Grenada|GE Georgia|GF French Guiana|GG Guernsey|GH Ghana|\
    GI Gibraltar|GL Greenland|GM Gambia|GN Guinea|GP Guadeloupe|GQ Equatorial Guinea|GR Greece|GS South Georgia & South Sandwich Islands|GT Guatemala|\
    GU Guam|GW Guinea-Bissau|GY Guyana|HK Hong Kong SAR China|HM Heard Island & McDonald Islands|HN Honduras|HR Croatia|HT Haiti|HU Hungary|ID Indonesia|\
    IE Ireland|IL Israel|IM Isle of Man|IN India|IO British Indian Ocean Territory|IQ Iraq|IR Iran|IS Iceland|IT Italy|JE Jersey|JM Jamaica|JO Jordan|\
    JP Japan|KE Kenya|KG Kyrgyzstan|KH Cambodia|KI Kiribati|KM Comoros|KN St. Kitts & Nevis|KP North Korea|KR South Korea|KW Kuwait|KY Cayman Islands|\
    KZ Kazakhstan|LA Laos|LB Lebanon|LC St. Lucia|LI Liechtenstein|LK Sri Lanka|LR Liberia|LS Lesotho|LT Lithuania|LU Luxembourg|LV Latvia|LY Libya|\
    MA Morocco|MC Monaco|MD Moldova|ME Montenegro|MF St. Martin|MG Madagascar|MH Marshall Islands|MK North Macedonia|ML Mali|MM Myanmar (Burma)|\
    MN Mongolia|MO Macao SAR China|MP Northern Mariana Islands|MQ Martinique|MR Mauritania|MS Montserrat|MT Malta|MU Mauritius|MV Maldives|MW Malawi|\
    MX Mexico|MY Malaysia|MZ Mozambique|NA Namibia|NC New Caledonia|NE Niger|NF Norfolk Island|NG Nigeria|NI Nicaragua|NL Netherlands|NO Norway|NP Nepal|\
    NR Nauru|NU Niue|NZ New Zealand|OM Oman|PA Panama|PE Peru|PF French Polynesia|PG Papua New Guinea|PH Philippines|PK Pakistan|PL Poland|\
    PM St. Pierre & Miquelon|PN Pitcairn Islands|PR Puerto Rico|PS Palestinian Territories|PT Portugal|PW Palau|PY Paraguay|QA Qatar|RE Réunion|RO Romania|\
    RS Serbia|RU Russia|RW Rwanda|SA Saudi Arabia|SB Solomon Islands|SC Seychelles|SD Sudan|SE Sweden|SG Singapore|\
    SH St. Helena, Ascension & Tristan da Cunha|SI Slovenia|SJ Svalbard & Jan Mayen|SK Slovakia|SL Sierra Leone|SM San Marino|SN Senegal|SO Somalia|\
    SR Suriname|SS South Sudan|ST São Tomé & Príncipe|SV El Salvador|SX Sint Maarten|SY Syria|SZ Eswatini|TC Turks & Caicos Islands|TD Chad|\
    TF French Southern and Antarctic Lands|TG Togo|TH Thailand|TJ Tajikistan|TK Tokelau|TL Timor-Leste|TM Turkmenistan|TN Tunisia|TO Tonga|TR Türkiye|\
    TT Trinidad & Tobago|TV Tuvalu|TW Taiwan|TZ Tanzania|UA Ukraine|UG Uganda|UM U.S. Outlying Islands|US United States|UY Uruguay|UZ Uzbekistan|\
    VA Vatican City|VC St. Vincent & Grenadines|VE Venezuela|VG British Virgin Islands|VI U.S. Virgin Islands|VN Vietnam|VU Vanuatu|WF Wallis & Futuna|\
    WS Samoa|XK Kosovo|YE Yemen|YT Mayotte|ZA South Africa|ZM Zambia|ZW Zimbabwe";

/// What else they're called, as `plain` writes it (in `fields.js` too, `COUNTRY_ALSO`; its test compares them).
const COUNTRY_ALSO: &str = "\
    usa US|u s a US|u s US|united states of america US|america US|uk GB|u k GB|gbr GB|great britain GB|england GB|scotland GB|wales GB|northern ireland GB|\
    united kingdom of great britain northern ireland GB|holland NL|czech republic CZ|turkey TR|korea KR|korea republic of KR|republic of korea KR|\
    korea democratic people s republic of KP|russian federation RU|viet nam VN|iran islamic republic of IR|syrian arab republic SY|moldova republic of MD|\
    republic of moldova MD|tanzania united republic of TZ|united republic of tanzania TZ|bolivia plurinational state of BO|venezuela bolivarian republic of VE|\
    lao people s democratic republic LA|brunei darussalam BN|macedonia MK|swaziland SZ|burma MM|myanmar MM|cabo verde CV|ivory coast CI|congo CG|\
    congo democratic republic of CD|democratic republic of congo CD|hong kong HK|macau MO|macao MO|taiwan province of china TW|palestine PS|\
    palestine state of PS|state of palestine PS|vatican VA|holy see VA|holy see vatican city state VA|uae AE|east timor TL|\
    micronesia federated states of FM|falkland islands malvinas FK|heard mcdonald islands HM|heard island mcdonald islands HM|saint helena SH|saint helena ascension tristan da cunha SH|french southern territories TF|french southern antarctic lands TF";

/// The states and provinces whose menus go by either: the United States' and Canada's (`fields.js`'s `STATES`).
const STATES: &str = "\
    AL Alabama|AK Alaska|AZ Arizona|AR Arkansas|CA California|CO Colorado|CT Connecticut|DE Delaware|DC District of Columbia|FL Florida|GA Georgia|\
    HI Hawaii|ID Idaho|IL Illinois|IN Indiana|IA Iowa|KS Kansas|KY Kentucky|LA Louisiana|ME Maine|MD Maryland|MA Massachusetts|MI Michigan|MN Minnesota|\
    MS Mississippi|MO Missouri|MT Montana|NE Nebraska|NV Nevada|NH New Hampshire|NJ New Jersey|NM New Mexico|NY New York|NC North Carolina|ND North Dakota|\
    OH Ohio|OK Oklahoma|OR Oregon|PA Pennsylvania|PR Puerto Rico|RI Rhode Island|SC South Carolina|SD South Dakota|TN Tennessee|TX Texas|UT Utah|VT Vermont|\
    VA Virginia|WA Washington|WV West Virginia|WI Wisconsin|WY Wyoming|AB Alberta|BC British Columbia|MB Manitoba|NB New Brunswick|\
    NL Newfoundland and Labrador|NS Nova Scotia|NT Northwest Territories|NU Nunavut|ON Ontario|PE Prince Edward Island|QC Quebec|SK Saskatchewan|YT Yukon";

/// Its words without accents, lower case, less "and" and "the".
fn plain(s: &str) -> String {
    let bare: String = s.nfd().filter(|c| !is_combining_mark(*c)).collect::<String>().to_lowercase();
    let words: Vec<_> = bare.split(|c: char| !c.is_alphanumeric()).filter(|w| !matches!(*w, "" | "and" | "the")).collect();
    // Not a lone ST, São Tomé's code.
    format!(" {}", words.join(" ")).replace(" st ", " saint ").trim_start().into()
}

/// The code in `table` for `text`, which is the code itself or the name.
fn code(table: &'static str, text: &str) -> Option<&'static str> {
    let w = plain(text);
    table.split('|').filter_map(|x| x.split_once(' ')).find(|(code, name)| w == code.to_lowercase() || w == plain(name)).map(|x| x.0)
}

/// The ISO code of the country `text` names, in English, or is the code of.
/// ponytail: not in other languages, as the extension can (the browser knows them); add CLDR's names if Android's menus need it.
pub fn country(text: &str) -> Option<&'static str> {
    let w = plain(text);
    COUNTRY_ALSO.split('|').filter_map(|x| x.rsplit_once(' ')).find(|x| x.0 == w).map(|x| x.1).or_else(|| code(COUNTRIES, text))
}

/// The code of the state or province `text` names, or is the code of.
pub fn state(text: &str) -> Option<&'static str> {
    code(STATES, text)
}

/// Which of a menu's `options`, as shown, is the country (or else the state) `text` names, by any name or its code.
pub fn option(countries: bool, text: &str, options: &[String]) -> Option<usize> {
    let code = if countries { country(text) } else { state(text) }?;
    let table = if countries { COUNTRIES } else { STATES };
    let mut names: Vec<String> = table.split('|').filter_map(|x| x.split_once(' ')).filter(|x| x.0 == code).map(|x| plain(x.1)).collect();
    names.push(code.to_lowercase());
    if countries {
        names.extend(COUNTRY_ALSO.split('|').filter_map(|x| x.rsplit_once(' ')).filter(|x| x.1 == code).map(|x| x.0.to_string()));
    }
    options.iter().position(|o| names.contains(&plain(o)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> [String; 6] {
        let a = read(text);
        [a.street, a.line2, a.city, a.state, a.postal, a.country]
    }

    #[test]
    fn reads_an_address() {
        for (text, want) in [
            ("1 Main St\nSpringfield, IL 62701\nUSA", ["1 Main St", "", "Springfield", "IL", "62701", "USA"]),
            ("1 Main St, Springfield, IL, 62701, US", ["1 Main St", "", "Springfield", "IL", "62701", "US"]),
            ("1 Main St, Apt 4, Springfield, IL 62701-1234", ["1 Main St", "Apt 4", "Springfield", "IL", "62701-1234", ""]),
            ("1 Main St, Rear flat, Springfield, 62701", ["1 Main St", "Rear flat", "Springfield", "", "62701", ""]),
            ("1 Main St, Springfield, Illinois, 62701", ["1 Main St", "", "Springfield", "Illinois", "62701", ""]),
            ("2 Work Rd\r\nApt 4\r\n62702 Springfield\r\nGermany", ["2 Work Rd", "Apt 4", "Springfield", "", "62702", "Germany"]),
            ("55 Water St, Unit 7\nVancouver BC V6B 1A1\nCanada", ["55 Water St", "Unit 7", "Vancouver", "BC", "V6B 1A1", "Canada"]),
            ("55 Water St, Vancouver, BC, V6B1A1", ["55 Water St", "", "Vancouver", "BC", "V6B1A1", ""]),
            ("10 Downing St\nLondon\nSW1A 2AA", ["10 Downing St", "", "London", "", "SW1A 2AA", ""]),
            ("10 Downing St, London SW1A 2AA, UK", ["10 Downing St", "", "London", "", "SW1A 2AA", "UK"]),
            // Letters before the postcode are the country's.
            ("1 Hauptstr\nD-10115 Berlin", ["1 Hauptstr", "", "Berlin", "", "10115", "Germany"]),
            ("1 Ring, CH-3000 Bern", ["1 Ring", "", "Bern", "", "3000", "CH"]),
            ("1 Hauptstr\nD-10115 Berlin\nDeutschland", ["1 Hauptstr", "", "Berlin", "", "10115", "Deutschland"]),
            // No town to tell: all of it stays, in the street.
            ("Unit 5\n1200 Market Street\nUSA", ["Unit 5, 1200 Market Street, USA", "", "", "", "", ""]),
            ("1 Main St", ["1 Main St", "", "", "", "", ""]),
            ("", ["", "", "", "", "", ""]),
            ("é1é 2AA", ["é1é 2AA", "", "", "", "", ""]),
        ] {
            assert_eq!(parts(text), want, "{text}");
        }
    }

    #[test]
    fn a_cards_address_becomes_its_fields() {
        let field = |label: &str, kind: &str, value: &str| Field { label: label.into(), kind: kind.into(), value: value.into(), ..Default::default() };
        let old = |f: Vec<Field>| vec![Section { title: String::new(), fields: f }, Section { title: "Bank".into(), fields: vec![field("Phone", "phone", "1")] }];
        let titles = |s: &[Section]| s.iter().map(|s| s.title.clone()).collect::<Vec<_>>();
        let mut s = old(vec![field("PIN", "concealed", "1"), field("Address", "address", "1 Main St\nSpringfield, IL 62701\nUSA")]);
        split("card", &mut s);
        assert_eq!(titles(&s), ["", "Billing address", "Bank"]);
        assert_eq!(s[0].fields.len(), 1);
        let shown: Vec<_> = s[1].fields.iter().map(|f| (f.label.as_str(), f.value.as_str())).collect();
        assert_eq!(shown, [("Street address", "1 Main St"), ("Apartment", ""), ("City", "Springfield"), ("State", "IL"), ("Postal code", "62701"), ("Country", "USA")]);
        // Again changes nothing, and a new card has them from the start.
        let once = s.clone();
        split("card", &mut s);
        assert_eq!(s, once);
        let mut new = crate::item::template("card").sections;
        assert_eq!(new[1], section(SECTION, &Address::default()));
        // Another one added is another section, by its own name if it has one.
        new[1].fields.push(field("Address", "address", ""));
        new[0].fields.push(field("Shipping address", "address", ""));
        split("card", &mut new);
        assert_eq!(titles(&new), ["", "Shipping address", "Billing address", "Address"]);
        // The only field of its section leaves none behind.
        let mut lone = vec![Section { title: "Home".into(), fields: vec![field("Address", "address", "x")] }];
        split("card", &mut lone);
        assert_eq!((titles(&lone), lone[0].fields.len()), (vec!["Home".to_string()], 6));
        let mut lone = vec![Section { title: "Home".into(), fields: vec![field("Shipping address", "address", "x")] }];
        split("card", &mut lone);
        assert_eq!(titles(&lone), ["Home: Shipping address"]);
        // The street of an address that has its other fields, and other kinds' addresses, stay.
        for (kind, f) in [("card", vec![field("Address", "address", "1 Main St"), field("City", "text", "Springfield")]), ("identity", vec![field("Address", "address", "1 Main St")])] {
            let mut s = old(f);
            let was = s.clone();
            split(kind, &mut s);
            assert_eq!(s, was);
        }
    }

    #[test]
    fn countries_and_states() {
        for (text, code) in [
            ("USA", "US"), ("us", "US"), ("United States of America", "US"), ("UK", "GB"), ("The Netherlands", "NL"), ("Türkiye", "TR"), ("Turkey", "TR"),
            ("Bosnia and Herzegovina", "BA"), ("Saint Lucia", "LC"), ("Côte d'Ivoire", "CI"), ("Korea, Republic of", "KR"), ("Congo, the Democratic Republic of the", "CD"),
            ("Canada", "CA"),
        ] {
            assert_eq!(country(text), Some(code), "{text}");
        }
        let menu = |o: &[&str]| o.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(option(true, "USA", &menu(&["Country", "United Kingdom", "United States of America"])), Some(2));
        assert_eq!(option(true, "Russia", &menu(&["Romania", "Russian Federation"])), Some(1));
        assert_eq!(option(false, "IL", &menu(&["State", "Illinois"])), Some(1));
        assert_eq!(option(false, "Ontario", &menu(&["AB", "ON"])), Some(1));
        assert_eq!((option(true, "Narnia", &menu(&["Narnia"])), option(false, "IL", &menu(&["Indiana"]))), (None, None));
        assert_eq!((country("Narnia"), country(""), country("ZZ")), (None, None, None));
        assert_eq!((state("illinois"), state("BC"), state("Québec"), state("Bavaria")), (Some("IL"), Some("BC"), Some("QC"), None));
        assert!(COUNTRIES.split('|').all(|x| country(&x[..2]) == Some(&x[..2]) && country(&x[3..]) == Some(&x[..2])));
        assert!(COUNTRY_ALSO.split('|').all(|x| x.rsplit_once(' ').is_some_and(|(name, code)| plain(name) == name && country(code) == Some(code))));
    }
}
