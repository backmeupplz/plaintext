//! How the apps say an item's History lines (UI.md "Item detail" → History) in their languages. The core writes them
//! in English (`Item::changes`, `Item::history_lines`), which the CLI and agents keep; an app looks each one up here
//! and translates the template it gives. The `/* i18n */` literals go into every app's strings (tools/i18n.py).

/// The lines that take no value.
const FIXED: [&str; 21] = [
    /* i18n */ "Edited", /* i18n */ "Created", /* i18n */ "Oldest version kept", /* i18n */ "Title added",
    /* i18n */ "Type changed", /* i18n */ "Website changed", /* i18n */ "Websites changed", /* i18n */ "Website added",
    /* i18n */ "Website removed", /* i18n */ "Fills only on its exact websites", /* i18n */ "Fills anywhere on its websites' sites",
    /* i18n */ "Notes edited", /* i18n */ "Notes hidden", /* i18n */ "Notes no longer hidden", /* i18n */ "Added to Favorites",
    /* i18n */ "Removed from Favorites", /* i18n */ "Archived", /* i18n */ "Unarchived",
    /* i18n */ "Related item added", /* i18n */ "Related item removed", /* i18n */ "Related items changed",
];
/// Most specific first: "{what} added" would take "3 websites added" and "Tag #x added" too.
const TEMPLATES: [&str; 12] = [
    /* i18n */ "Renamed from “{title}”", /* i18n */ "{n} websites added", /* i18n */ "{n} websites removed",
    /* i18n */ "Tag #{tag} added", /* i18n */ "Tag #{tag} removed", /* i18n */ "Attachment “{name}” added",
    /* i18n */ "Attachment “{name}” removed", /* i18n */ "Passkey for {site} added", /* i18n */ "Passkey for {site} removed",
    /* i18n */ "{what} added", /* i18n */ "{what} removed", /* i18n */ "{what} changed",
];

/// One History line as its English template and the one value it takes, if any: `{n}` a count (digits only),
/// `{what}` a field's label (a built-in one is translated like the item's labels), anything else said as it is. A line
/// neither list covers (a newer core's) is None: show it as written.
pub fn change_line(line: &str) -> Option<(&'static str, Option<(&'static str, &str)>)> {
    if let Some(f) = FIXED.iter().find(|f| **f == line) {
        return Some((f, None));
    }
    TEMPLATES.into_iter().find_map(|tpl| {
        let (open, rest) = tpl.split_once('{')?;
        let (name, close) = rest.split_once('}')?;
        let v = line.strip_prefix(open)?.strip_suffix(close).filter(|v| !v.is_empty())?;
        (name != "n" || v.bytes().all(|b| b.is_ascii_digit())).then_some((tpl, Some((name, v))))
    })
}

#[cfg(test)]
mod tests {
    use super::change_line as m;

    #[test]
    fn change_lines_by_template() {
        assert_eq!(m("3 websites added"), Some(("{n} websites added", Some(("n", "3")))));
        assert_eq!(m("+3 websites added"), Some(("{what} added", Some(("what", "+3 websites")))));
        assert_eq!(m("Tag #x added"), Some(("Tag #{tag} added", Some(("tag", "x")))));
        assert_eq!(m("Password changed"), Some(("{what} changed", Some(("what", "Password")))));
        assert_eq!(m("Renamed from “Big “Bank””"), Some(("Renamed from “{title}”", Some(("title", "Big “Bank”")))));
        assert_eq!(m("Attachment “a.pdf” removed"), Some(("Attachment “{name}” removed", Some(("name", "a.pdf")))));
        assert_eq!(m("Archived"), Some(("Archived", None)));
        assert_eq!(m("Something new"), None);
    }
}
