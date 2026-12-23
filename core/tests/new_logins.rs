//! Settings' *New logins fill only on their subdomain*. The setting is the whole process's, so this runs in one of its own.

use plaintext_core::item::{Item, set_new_logins_exact, template};
use plaintext_core::template::Template;

#[test]
fn new_logins_follow_the_setting() {
    let own = Template::of(&Item { title: "Work login".into(), ..template("login") });
    assert!(template("login").exact_host && own.item().exact_host, "on until the app says otherwise");
    set_new_logins_exact(false);
    assert!(!template("login").exact_host && !own.item().exact_host);
    set_new_logins_exact(true);
    assert!(template("login").exact_host && !template("card").exact_host);
}
