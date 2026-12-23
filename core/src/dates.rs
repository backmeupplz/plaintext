//! The values of `date` and `month_year` fields, kept as `YYYY-MM-DD` and `YYYY-MM` and shown and typed in the
//! system's own regional format (DESIGN "Field names and dates"). A platform says what that is with `sample`: how it writes
//! 22 November 2033 as a short date, a day whose parts each have their own digits. So there's no pattern language to agree on (ICU's, .NET's,
//! strftime's), and a format someone set by hand works too.
//!
//! Nothing here loses text: what can't be read as a date comes back as it is, in both directions.

use crate::findings::days;

/// A digit in any of the scripts a phone's keyboard may type.
fn digit(c: char) -> Option<char> {
    let zero = [0x0660, 0x06F0, 0x0966, 0x09E6, 0x0E50, 0xFF10].into_iter().find(|z| (*z..*z + 10).contains(&(c as u32)));
    match zero {
        Some(z) => char::from_digit(c as u32 - z, 10),
        None => Some(c).filter(char::is_ascii_digit),
    }
}

/// `sample`'s order (of `d`, `m` and `y`) and separator.
fn format_of(sample: &str) -> ([char; 3], char) {
    let sep = sample.chars().find(|c| "/.-".contains(*c)).unwrap_or(if sample.is_empty() { '-' } else { '/' });
    let ascii: String = sample.chars().map(|c| digit(c).unwrap_or(c)).collect();
    // A year of another calendar is whatever has other digits.
    let part = |n: &str| match n { "22" => 'd', "11" => 'm', _ => 'y' };
    let order: Vec<char> = ascii.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(part).collect();
    let order = match order[..] {
        ['d', 'm', 'y'] | ['m', 'd', 'y'] => [order[0], order[1], order[2]],
        // The month in words, after the day or before it.
        ['d', 'y'] if ascii.split("22").nth(1).is_some_and(|rest| rest.chars().any(char::is_alphabetic)) => ['d', 'm', 'y'],
        ['d', 'y'] => ['m', 'd', 'y'],
        _ => ['y', 'm', 'd'],
    };
    (order, sep)
}

/// The parts a field of `kind` has, in `order`; `None` for a kind that isn't a date's.
fn parts(kind: &str, order: [char; 3]) -> Option<Vec<char>> {
    match kind {
        "date" => Some(order.to_vec()),
        "month_year" => Some(order.into_iter().filter(|p| *p != 'd').collect()),
        _ => None,
    }
}

/// A date that exists, in years people's documents have. It leaves out another calendar's years (2570, 1448), which
/// would be stored as days centuries away.
fn real(y: i64, m: i64, d: i64) -> bool {
    (1800..2400).contains(&y) && days(y, m, d).is_some()
}

/// The numbers of a typed date and how many digits each has: `None` when there's more in it than numbers and what
/// separates them.
fn numbers(text: &str) -> Option<Vec<(i64, usize)>> {
    let mut out: Vec<(i64, usize)> = vec![];
    let mut inside = false;
    for c in text.trim().chars() {
        match digit(c) {
            Some(c) => {
                if !inside {
                    out.push((0, 0));
                }
                let n = out.last_mut()?;
                *n = (n.0 * 10 + i64::from(c as u8 - b'0'), n.1 + 1);
                if n.1 > 4 {
                    return None;
                }
                inside = true;
            }
            // Between, before or after: the separators, a space, a direction mark, or the characters for year, month and day.
            None if c.is_whitespace() || "/.-,\u{200e}\u{200f}\u{61c}年月日년월일".contains(c) => inside = false,
            None => return None,
        }
    }
    Some(out)
}

/// The year and month `text` names, for a card's expiry too: `YYYY-MM`, `MM/YYYY` or `MM/YY`, with any separator.
pub fn month(text: &str) -> Option<(i64, i64)> {
    let (y, m) = match numbers(text)?[..] {
        [(y, 4), (m, 1..=2)] => (y, m),
        [(m, 1..=2), (y, 4)] => (y, m),
        // As cards print it.
        [(m, 1..=2), (y, 2)] => (2000 + y, m),
        _ => return None,
    };
    real(y, m, 1).then_some((y, m))
}

fn date(text: &str, order: [char; 3]) -> Option<(i64, i64, i64)> {
    // The two digits of a year: 1950 to 2049, as Windows reads them.
    // ponytail: a fixed window, one that moves with today's date when 2049 is near.
    let year = |(n, digits)| match digits {
        4 => Some(n),
        2 => Some(if n < 50 { 2000 + n } else { 1900 + n }),
        _ => None,
    };
    let (y, m, d) = match (&numbers(text)?[..], order) {
        // Year first says the rest.
        (&[(y, 4), (m, 1..=2), (d, 1..=2)], _) => (y, m, d),
        (&[(d, 1..=2), (m, 1..=2), y], ['d', 'm', 'y']) => (year(y)?, m, d),
        (&[(m, 1..=2), (d, 1..=2), y], ['m', 'd', 'y']) => (year(y)?, m, d),
        (&[y @ (_, 2), (m, 1..=2), (d, 1..=2)], ['y', 'm', 'd']) => (year(y)?, m, d),
        // Day or month first where neither is usual: only if just one of the two is a date.
        (&[(a, 1..=2), (b, 1..=2), (y, 4)], ['y', 'm', 'd']) => match (real(y, b, a), real(y, a, b)) {
            (true, false) => (y, b, a),
            (false, true) => (y, a, b),
            (true, true) if a == b => (y, a, b),
            _ => return None,
        },
        _ => return None,
    };
    real(y, m, d).then_some((y, m, d))
}

/// What to keep for what someone typed in a field of `kind`: the one form every device reads, or the text as it is when
/// it isn't a date (or the field isn't one).
pub fn read(kind: &str, text: &str, sample: &str) -> String {
    let kept = match kind {
        "date" => date(text, format_of(sample).0).map(|(y, m, d)| format!("{y}-{m:02}-{d:02}")),
        "month_year" => month(text).map(|(y, m)| format!("{y}-{m:02}")),
        _ => None,
    };
    kept.unwrap_or_else(|| text.to_string())
}

/// How a kept value shows and starts in the editor: in the system's format when it's one `read` gives (or a month as
/// `MM/YYYY`, which nobody can take for another), else as it is.
pub fn show(kind: &str, value: &str, sample: &str) -> String {
    let (order, sep) = format_of(sample);
    let Some(order) = parts(kind, order) else { return value.to_string() };
    let is = |mask: &str| value.len() == mask.len() && value.bytes().zip(mask.bytes()).all(|(v, m)| if m == b'0' { v.is_ascii_digit() } else { v == m });
    let ymd = match kind {
        "date" if is("0000-00-00") => date(value, ['y', 'm', 'd']),
        "month_year" if is("0000-00") || is("00/0000") => month(value).map(|(y, m)| (y, m, 1)),
        _ => None,
    };
    let Some((y, m, d)) = ymd else { return value.to_string() };
    order.iter().map(|p| match p { 'd' => format!("{d:02}"), 'm' => format!("{m:02}"), _ => y.to_string() }).collect::<Vec<_>>().join(&sep.to_string())
}

/// What to type in a field of `kind`, such as `DD/MM/YYYY`. Empty for a kind that isn't a date's.
pub fn hint(kind: &str, sample: &str) -> String {
    let (order, sep) = format_of(sample);
    parts(kind, order).map(|o| o.iter().map(|p| match p { 'd' => "DD", 'm' => "MM", _ => "YYYY" }).collect::<Vec<_>>().join(&sep.to_string())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: &str = "22/11/2033";
    const US: &str = "11/22/33";
    const DE: &str = "22.11.33";
    const JA: &str = "2033年11月22日";
    const SE: &str = "2033-11-22";

    #[test]
    fn a_format_from_how_the_system_writes_a_day() {
        for (sample, day, month) in [
            (GB, "DD/MM/YYYY", "MM/YYYY"), (US, "MM/DD/YYYY", "MM/YYYY"), (DE, "DD.MM.YYYY", "MM.YYYY"), (JA, "YYYY/MM/DD", "YYYY/MM"), (SE, "YYYY-MM-DD", "YYYY-MM"),
            ("2033. 11. 22.", "YYYY.MM.DD", "YYYY.MM"), ("22.11.2033 г.", "DD.MM.YYYY", "MM.YYYY"), ("22\u{200f}/11\u{200f}/2033", "DD/MM/YYYY", "MM/YYYY"), ("٢٢/١١/٢٠٣٣", "DD/MM/YYYY", "MM/YYYY"),
            // The month in words, another calendar's year, nothing.
            ("22 Nov 2033", "DD/MM/YYYY", "MM/YYYY"), ("Tue 22 Nov 2033", "DD/MM/YYYY", "MM/YYYY"), ("22/11/2576", "DD/MM/YYYY", "MM/YYYY"), ("22-Nov-33", "DD-MM-YYYY", "MM-YYYY"), ("Tuesday, November 22, 2033", "MM/DD/YYYY", "MM/YYYY"), ("", "YYYY-MM-DD", "YYYY-MM"), ("?", "YYYY/MM/DD", "YYYY/MM"),
        ] {
            assert_eq!((hint("date", sample).as_str(), hint("month_year", sample).as_str()), (day, month), "{sample}");
        }
        assert_eq!(hint("text", GB), "");
    }

    #[test]
    fn typed_in_the_systems_format_kept_in_one() {
        for (sample, typed, kept) in [
            (GB, "31/12/2027", "2027-12-31"), (US, "12/31/2027", "2027-12-31"), (GB, "05/12/2027", "2027-12-05"), (US, "05/12/2027", "2027-05-12"), (GB, "5.12.2027", "2027-12-05"), (DE, " 5. 12. 2027 ", "2027-12-05"),
            (JA, "2027/12/5", "2027-12-05"), (JA, "2027年12月5日", "2027-12-05"), (GB, "2027-12-05", "2027-12-05"), (US, "2027-12-05", "2027-12-05"), (GB, "٠٥/١٢/٢٠٢٧", "2027-12-05"), (GB, "05/12/27", "2027-12-05"), (DE, "5.12.85", "1985-12-05"),
            (SE, "27-12-05", "2027-12-05"), (SE, "31/12/2027", "2027-12-31"), (SE, "12/31/2027", "2027-12-31"), (SE, "05/05/2027", "2027-05-05"), (GB, "29/02/2028", "2028-02-29"),
            // Not a date, or one that could be two: kept as typed.
            (SE, "05/12/2027", "05/12/2027"), (GB, "12/31/2027", "12/31/2027"), (GB, "31/02/2027", "31/02/2027"), (GB, "29/02/2027", "29/02/2027"), (GB, "5 May 2027", "5 May 2027"), (GB, "05/12/202", "05/12/202"), (GB, "05/12", "05/12"),
            (GB, "", ""), (GB, " ", " "), (GB, "never", "never"), (GB, "05/12/2570", "05/12/2570"), (GB, "-1/2/2027x", "-1/2/2027x"), (GB, "99999999999999999999", "99999999999999999999"), (GB, "05122027", "05122027"),
        ] {
            assert_eq!(read("date", typed, sample), kept, "{typed} on {sample}");
        }
        for sample in [GB, US, DE, JA, SE] {
            for (typed, kept) in [
                ("05/2027", "2027-05"), ("5/27", "2027-05"), ("05/27", "2027-05"), ("05 / 27", "2027-05"), ("05.2027", "2027-05"), ("05-27", "2027-05"), ("2027-05", "2027-05"), ("2027/5", "2027-05"), ("2027年5月", "2027-05"),
                ("13/27", "13/27"), ("0527", "0527"), ("May 2027", "May 2027"), ("27", "27"), ("01/05/2027", "01/05/2027"), ("", ""),
            ] {
                assert_eq!(read("month_year", typed, sample), kept, "{typed} on {sample}");
            }
        }
        assert_eq!(read("text", "05/12/2027", GB), "05/12/2027", "only a date's field");
    }

    #[test]
    fn shown_as_the_system_writes_it_or_as_it_is() {
        for (sample, day, month) in [(GB, "05/12/2027", "12/2027"), (US, "12/05/2027", "12/2027"), (DE, "05.12.2027", "12.2027"), (JA, "2027/12/05", "2027/12"), (SE, "2027-12-05", "2027-12")] {
            assert_eq!(show("date", "2027-12-05", sample), day);
            assert_eq!(show("month_year", "2027-12", sample), month);
            // As the Linux app before this kept what was typed.
            assert_eq!(show("month_year", "12/2027", sample), month);
            // What's shown reads back as what's kept.
            assert_eq!(read("date", day, sample), "2027-12-05");
            assert_eq!(read("month_year", month, sample), "2027-12");
            for (kind, v) in [("date", "04/05/2027"), ("date", "31.12.2027"), ("date", "2027-02-30"), ("date", "2027-12"), ("date", "0001-01-01"), ("date", "2027-12-05T00:00:00Z"), ("month_year", "05/27"), ("month_year", "2027-13"), ("month_year", "2027-12-05"), ("month_year", "soon"), ("date", ""), ("date", "٢٠٢٧-١٢-٠"), ("text", "2027-12-05")] {
                assert_eq!(show(kind, v, sample), v, "{kind} {v}");
            }
        }
    }
}
