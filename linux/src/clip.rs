//! Copies that clear themselves, on Wayland too.
//!
//! On Wayland the app that copied serves every paste itself, and only a focused window may take the clipboard back.
//! So a copy is served from a provider whose text is wiped when the time is up: from then on a paste gets nothing,
//! even if the compositor still lists Plaintext as the owner. The clipboard is also handed back (`set_content(None)`)
//! while Plaintext still owns it, so another app's later copy is never touched, and once a Plaintext window has the
//! focus: GNOME's Mutter keeps its own copy of every text and puts that back when its owner goes, so it's given an empty
//! text to keep first, which only a focused window can do. The copy also says
//! `x-kde-passwordManagerHint: secret`, which clipboard managers (KDE's Klipper, cliphist, GNOME extensions) read as
//! "don't keep this in the history".

use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::RefCell;
use zeroize::Zeroizing;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SecretText {
        pub text: RefCell<Option<Zeroizing<Vec<u8>>>>,
        pub hint: std::cell::Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SecretText {
        const NAME: &'static str = "PlaintextSecretText";
        type Type = super::SecretText;
        type ParentType = gdk::ContentProvider;
    }

    impl ObjectImpl for SecretText {}

    impl ContentProviderImpl for SecretText {
        fn formats(&self) -> gdk::ContentFormats {
            let mut b = gdk::ContentFormatsBuilder::new().add_mime_type("text/plain;charset=utf-8").add_mime_type("text/plain").add_mime_type("UTF8_STRING");
            if self.hint.get() {
                b = b.add_mime_type(HINT);
            }
            b.build()
        }

        fn write_mime_type_future(
            &self,
            mime_type: &str,
            stream: &gio::OutputStream,
            io_priority: glib::Priority,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), glib::Error>> + 'static>> {
            let bytes: Vec<u8> = if mime_type.eq_ignore_ascii_case(HINT) {
                b"secret".to_vec()
            } else {
                // Cleared: an empty paste.
                self.text.borrow().as_ref().map(|t| t.to_vec()).unwrap_or_default()
            };
            let stream = stream.clone();
            Box::pin(async move {
                // Handed over and back whole, so the only copy is wiped when it's done.
                stream.write_all_future(Zeroizing::new(bytes), io_priority).await.map_err(|(_, e)| e)?;
                Ok(())
            })
        }
    }
}

glib::wrapper! {
    pub struct SecretText(ObjectSubclass<imp::SecretText>) @extends gdk::ContentProvider;
}

const HINT: &str = "x-kde-passwordManagerHint";

/// One copy, until it's cleared.
pub struct Copied {
    provider: SecretText,
    timer: RefCell<Option<glib::SourceId>>,
}

impl Copied {
    /// Wipe the text and hand the clipboard back if Plaintext still owns it. False while it can't be: no Plaintext window
    /// has the focus, so Plaintext goes on owning it, and a paste gets nothing (`Model::clipboard_focus` tries again).
    pub fn clear(&self) -> bool {
        if let Some(t) = self.timer.borrow_mut().take() {
            t.remove();
        }
        self.provider.imp().text.borrow_mut().take();
        let ours = |c: &gdk::Clipboard| c.is_local() && c.content().is_some_and(|p| p == *self.provider.upcast_ref::<gdk::ContentProvider>());
        let Some(c) = crate::model::clipboard().filter(ours) else { return true };
        if crate::autotype::wayland() && !crate::autotype::plaintext_in_front() {
            return false;
        }
        let empty: SecretText = glib::Object::new();
        empty.imp().hint.set(true);
        c.set_content(Some(empty.upcast_ref::<gdk::ContentProvider>())).ok();
        c.set_content(None::<&gdk::ContentProvider>).ok();
        true
    }

    /// The text is wiped already.
    pub fn cleared(&self) -> bool {
        self.provider.imp().text.borrow().is_none()
    }
}

/// Put `text` on the clipboard, cleared after `seconds` (0: never); a `secret` stays out of clipboard histories.
pub fn copy(text: &str, seconds: u32, secret: bool) -> std::rc::Rc<Copied> {
    let provider: SecretText = glib::Object::new();
    *provider.imp().text.borrow_mut() = Some(Zeroizing::new(text.as_bytes().to_vec()));
    provider.imp().hint.set(secret);
    if let Some(c) = crate::model::clipboard() {
        let _ = c.set_content(Some(provider.upcast_ref::<gdk::ContentProvider>()));
    }
    let copied = std::rc::Rc::new(Copied { provider, timer: RefCell::new(None) });
    if seconds > 0 {
        let weak = std::rc::Rc::downgrade(&copied);
        let id = glib::timeout_add_seconds_local_once(seconds, move || {
            if let Some(c) = weak.upgrade() {
                c.timer.borrow_mut().take();
                c.clear();
            }
        });
        *copied.timer.borrow_mut() = Some(id);
    }
    copied
}
