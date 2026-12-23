//! Item links (DESIGN "Related items and item links"): an address that opens one item in Plaintext, for someone who
//! already has its vault. It holds the vault's and the item's random ids and nothing else, so whoever reads it (a chat
//! server, another app that claims the scheme) learns nothing and can open nothing. Any page or program can open one,
//! so an app that gets a link only ever shows the item.

use crate::api::Hex;
use crate::item::Item;

/// What the apps register with the system: `plaintext://item/<vault>/<item>`.
pub const PREFIX: &str = "plaintext://item/";
/// The same in the web app's address, after the `#`, which a browser never sends to a server.
pub const FRAGMENT: &str = "#item/";

/// The link that opens `item` in `vault`, for the apps, or in the web app at `page` (its own address).
pub fn item_link(page: Option<&str>, vault: &Hex, item: &Hex) -> String {
    match page {
        Some(p) => format!("{}{FRAGMENT}{vault}/{item}", p.split('#').next().unwrap_or_default()),
        None => format!("{PREFIX}{vault}/{item}"),
    }
}

/// The vault and item a link names, in either form, or None for anything else. Nothing in it is contacted or shown,
/// so the web form's host may be any: only the two ids are read, exactly.
pub fn parse(link: &str) -> Option<(Hex, Hex)> {
    let link = link.trim();
    let head = |p: &str| link.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p));
    let ids = if head(PREFIX) {
        &link[PREFIX.len()..]
    } else if head("https://") || head("http://") {
        link.split_once(FRAGMENT)?.1
    } else {
        link.strip_prefix(FRAGMENT)?
    };
    let (vault, item) = ids.split_once('/')?;
    Some((vault.parse().ok()?, item.parse().ok()?))
}

/// What an app's search looks for: the item a pasted link names, or else what an item says (`Item::matches`).
pub enum Query<'a> {
    Item(Hex, Hex),
    Text(&'a str),
}

impl<'a> Query<'a> {
    pub fn new(q: &'a str) -> Self {
        parse(q).map_or(Query::Text(q.trim()), |(v, i)| Query::Item(v, i))
    }

    pub fn finds(&self, vault: &Hex, id: &Hex, item: &Item) -> bool {
        match self {
            Query::Item(v, i) => (v, i) == (vault, id),
            Query::Text(q) => q.is_empty() || item.matches(q),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip_and_nothing_else_parses() {
        let (v, i) = (Hex([0xab; 16]), Hex([1; 16]));
        let link = item_link(None, &v, &i);
        assert_eq!(link, format!("plaintext://item/{v}/{i}"));
        assert_eq!(parse(&link), Some((v, i)));
        assert_eq!(parse(&format!("  {link}\n")), Some((v, i)), "pasted");
        assert_eq!(parse(&format!("PLAINTEXT://ITEM/{v}/{i}")), Some((v, i)), "a system may change the case");
        let web = item_link(Some("https://getplaintext.org/app/#old"), &v, &i);
        assert_eq!(web, format!("https://getplaintext.org/app/#item/{v}/{i}"));
        assert_eq!((parse(&web), parse(&web[web.find('#').unwrap()..])), (Some((v, i)), Some((v, i))));
        let long = format!("plaintext://item/{}", "a".repeat(1 << 20));
        for bad in [
            "",
            "plaintext:",
            "plaintext://",
            "plaintext://item/",
            "plaintext://item//",
            "https://example.com/",
            "https://example.com/#item/",
            "ｐlaintext://item/é/é",
            &long,
            &format!("plaintext:item/{v}/{i}"),
            &format!("plaintext://copy/{v}/{i}"),
            &format!("plaintext://item/{v}"),
            &format!("plaintext://item/{v}/{i}/"),
            &format!("plaintext://item/{v}/{i}?copy=password"),
            &format!("plaintext://item/{v}/{i}#x"),
            &format!("plaintext://item/{v}/{i}00"),
            &format!("plaintext://item/{v}/../{i}"),
            &format!("plaintext://item/{v}/{}", "zz".repeat(16)),
            &format!("plaintext://user@item/{v}/{i}"),
            &format!("javascript:alert(1)#item/{v}/{i}"),
            &format!("{v}/{i}"),
        ] {
            assert_eq!(parse(bad), None, "{bad:.80}");
        }
    }
}
