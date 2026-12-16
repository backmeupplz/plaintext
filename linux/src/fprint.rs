//! Fingerprint checks through fprintd on the system bus (net.reactivated.Fprint), the service behind `fprintd-enroll`,
//! GNOME's and KDE's fingerprint settings and Omarchy's `omarchy-setup-fingerprint`. Its polkit rule lets the user at
//! the computer verify their own finger without a password.
//!
//! A match is a yes or no from fprintd: nothing here is sealed to the finger the way Android's Keystore and Apple's
//! Secure Enclave seal keys. DESIGN.md says what that means.

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const BUS: &str = "net.reactivated.Fprint";
const TIMEOUT: i32 = 10_000;

/// What this computer offers.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// fprintd isn't running, or no reader is plugged in.
    NoReader,
    /// A reader, but no finger enrolled for this user.
    NotEnrolled,
    Ready,
    /// fprintd didn't answer (a timeout, or it's restarting): there may well be a reader, so look again later.
    NoAnswer,
}

/// What a failed fprintd call says: only these names are a definite answer.
fn status_of(e: &glib::Error) -> Status {
    match gio::DBusError::remote_error(e).as_deref() {
        Some("net.reactivated.Fprint.Error.NoSuchDevice" | "org.freedesktop.DBus.Error.ServiceUnknown") => Status::NoReader,
        Some("net.reactivated.Fprint.Error.NoEnrolledPrints") => Status::NotEnrolled,
        // PermissionDenied included: fprintd says it too when polkit itself fails (restarting, say).
        _ => Status::NoAnswer,
    }
}

async fn proxy(path: &str, iface: &str) -> Result<gio::DBusProxy, glib::Error> {
    gio::DBusProxy::for_bus_future(gio::BusType::System, gio::DBusProxyFlags::DO_NOT_AUTO_START_AT_CONSTRUCTION, None, BUS, path, iface).await
}

/// The reader, or why not. No system bus at all (a sandbox, say) counts as no reader, and so does a snap: snapd has no
/// interface that lets one reach fprintd.
async fn device() -> Result<gio::DBusProxy, Status> {
    if crate::store::in_snap() {
        return Err(Status::NoReader);
    }
    let manager = proxy("/net/reactivated/Fprint/Manager", "net.reactivated.Fprint.Manager").await.map_err(|_| Status::NoReader)?;
    // Starts fprintd on demand (it's D-Bus activated and exits when idle).
    let r = manager.call_future("GetDefaultDevice", None, gio::DBusCallFlags::NONE, TIMEOUT).await.map_err(|e| status_of(&e))?;
    let path: glib::variant::ObjectPath = r.child_value(0).get().ok_or(Status::NoAnswer)?;
    proxy(path.as_str(), "net.reactivated.Fprint.Device").await.map_err(|_| Status::NoAnswer)
}

pub async fn status() -> Status {
    let dev = match device().await {
        Ok(d) => d,
        Err(s) => return s,
    };
    // "" is the user calling; no claim is needed to list.
    match dev.call_future("ListEnrolledFingers", Some(&("",).to_variant()), gio::DBusCallFlags::NONE, TIMEOUT).await {
        Ok(v) => match v.child_value(0).get::<Vec<String>>() {
            Some(f) if !f.is_empty() => Status::Ready,
            _ => Status::NotEnrolled,
        },
        // fprintd says NoEnrolledPrints rather than an empty list; a timeout or a restart is no answer.
        Err(e) => status_of(&e),
    }
}

/// How a check ended.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Matched,
    /// Too many fingers that didn't match, the reader went away, or fprintd refused: use the password.
    Failed(String),
    Cancelled,
}

/// What a check started with [`Verify::start_when_free`] is doing, before it ends.
#[derive(Debug, PartialEq)]
pub enum Reader {
    /// Another app has the reader (a desktop lock screen that read a finger, `sudo` waiting for one): asked again
    /// about once a second.
    Busy,
    /// Claimed and waiting for a finger.
    Listening,
}

pub const BUSY: &str = "Another app is using the fingerprint reader. Use your password, or try again.";

/// fprintd's answer when another program has claimed the reader.
fn in_use(e: &glib::Error) -> bool {
    gio::DBusError::remote_error(e).as_deref() == Some("net.reactivated.Fprint.Error.AlreadyInUse") || e.message().contains("AlreadyInUse")
}

/// A failed check's reason without "Use your password", for a place that has no password to fall back on.
pub fn reason(text: &str) -> &str {
    text.split(" Use your password").next().unwrap_or(text)
}

/// A check in progress. Dropping it doesn't stop it: call [`Verify::cancel`] (the reader stays claimed until then,
/// and `sudo` can't use it meanwhile).
#[derive(Clone)]
pub struct Verify {
    state: Rc<VerifyState>,
}

struct VerifyState {
    device: RefCell<Option<gio::DBusProxy>>,
    done: Cell<bool>,
    /// Set by [`Verify::cancel`] at once, so the claim loop stops before its delayed release has run.
    cancelled: Cell<bool>,
    signal: RefCell<Option<glib::SignalHandlerId>>,
    progress: Box<dyn Fn(&str)>,
    /// Set for a check that waits out a busy reader.
    reader: Option<Box<dyn Fn(Reader)>>,
    on_done: RefCell<Option<Box<dyn FnOnce(Outcome)>>>,
}

/// Wrong fingers allowed before it gives up, like a phone's prompt.
const TRIES: u32 = 5;

thread_local! {
    /// Checks that claimed the reader (or are claiming it) and haven't released it yet. fprintd lets one claim at a
    /// time, and a cancelled check releases it asynchronously, so the next one waits for that.
    static HELD: Cell<u32> = const { Cell::new(0) };
}

fn held(change: i32) -> u32 {
    HELD.with(|h| {
        h.set(h.get().saturating_add_signed(change));
        h.get()
    })
}

/// A VerifyStatus signal from the unique name that owns fprintd's name right now, and nothing else.
fn from_fprintd(sender: Option<&str>, owner: Option<&str>, name: &str) -> bool {
    name == "VerifyStatus" && sender.is_some() && sender == owner
}

impl Verify {
    /// Claim the reader and wait for a finger. `progress` gets a sentence to show ("Lift your finger and try again");
    /// `on_done` gets the outcome once (a check cancelled mid-Claim may report before its delayed release; the next check waits for it).
    pub fn start(progress: impl Fn(&str) + 'static, on_done: impl FnOnce(Outcome) + 'static) -> Verify {
        Self::begin(Box::new(progress), None, Box::new(on_done))
    }

    /// Like [`Verify::start`], but a reader another app holds isn't the end: it's claimed again about once a second
    /// until it's free (cancel to stop). `reader` hears when it's busy and when it listens.
    pub fn start_when_free(progress: impl Fn(&str) + 'static, reader: impl Fn(Reader) + 'static, on_done: impl FnOnce(Outcome) + 'static) -> Verify {
        Self::begin(Box::new(progress), Some(Box::new(reader)), Box::new(on_done))
    }

    fn begin(progress: Box<dyn Fn(&str)>, reader: Option<Box<dyn Fn(Reader)>>, on_done: Box<dyn FnOnce(Outcome)>) -> Verify {
        let v = Verify {
            state: Rc::new(VerifyState {
                device: RefCell::new(None),
                done: Cell::new(false),
                cancelled: Cell::new(false),
                signal: RefCell::new(None),
                progress,
                reader,
                on_done: RefCell::new(Some(on_done)),
            }),
        };
        let this = v.clone();
        glib::spawn_future_local(async move {
            let Ok(dev) = device().await else { return this.finish(Outcome::Failed("The fingerprint reader isn't available. Use your password.".into())).await };
            let (mut tried_release, mut told_busy) = (false, false);
            loop {
                // An earlier check still letting go of the reader (bounded: each of its calls times out).
                while held(0) > 0 && !this.over() {
                    glib::timeout_future(std::time::Duration::from_millis(50)).await;
                }
                if this.over() {
                    return;
                }
                held(1);
                let Err(e) = dev.call_future("Claim", Some(&("",).to_variant()), gio::DBusCallFlags::NONE, TIMEOUT).await else { break };
                held(-1);
                let busy = in_use(&e);
                match &this.state.reader {
                    // Not holding `held` while it waits: a check of this app's own mustn't queue behind it.
                    Some(r) if busy => {
                        if this.over() {
                            return;
                        }
                        if !std::mem::replace(&mut tried_release, true) {
                            // A claim of this app's own that a failed Release left behind (fprintd refuses this for
                            // another app's claim), or it would wait for itself forever. Counted in `held`, so no
                            // other check of this app claims meanwhile and loses its claim to this Release.
                            held(1);
                            let freed = dev.call_future("Release", None, gio::DBusCallFlags::NONE, TIMEOUT).await.is_ok();
                            held(-1);
                            if this.over() {
                                return;
                            }
                            if freed {
                                continue;
                            }
                        }
                        if !std::mem::replace(&mut told_busy, true) {
                            r(Reader::Busy);
                        }
                        glib::timeout_future(std::time::Duration::from_secs(1)).await;
                    }
                    _ => return this.finish(Outcome::Failed((if busy { BUSY } else { "Couldn't use the fingerprint reader. Use your password." }).into())).await,
                }
            }
            *this.state.device.borrow_mut() = Some(dev.clone());
            // Cancelled while claiming: let it go again.
            if this.over() {
                return this.release().await;
            }
            let tries = Rc::new(Cell::new(0u32));
            let me = this.clone();
            let owner = dev.downgrade();
            let id = dev.connect_local("g-signal", false, move |args| {
                let sender: Option<String> = args[1].get().ok().flatten();
                let name: String = args[2].get().unwrap_or_default();
                let params: glib::Variant = args[3].get().ok()?;
                // Only fprintd's own: while it restarts the proxy has no owner to filter by, and another user's program
                // on the system bus could send a match of its own.
                if !from_fprintd(sender.as_deref(), owner.upgrade().and_then(|d| d.name_owner()).as_deref(), &name) {
                    return None;
                }
                let (result, done): (String, bool) = params.get()?;
                let me = me.clone();
                let tries = tries.clone();
                let progress_text = match result.as_str() {
                    "verify-retry-scan" => Some("Try again."),
                    "verify-swipe-too-short" => Some("That swipe was too short. Try again."),
                    "verify-finger-not-centered" => Some("Center your finger on the reader and try again."),
                    "verify-remove-and-retry" => Some("Lift your finger and try again."),
                    _ => None,
                };
                if let Some(t) = progress_text {
                    (me.state.progress)(t);
                }
                if done {
                    glib::spawn_future_local(async move {
                        match result.as_str() {
                            "verify-match" => me.finish(Outcome::Matched).await,
                            "verify-no-match" if tries.get() + 1 < TRIES => {
                                tries.set(tries.get() + 1);
                                (me.state.progress)("That finger didn't match. Try again.");
                                me.restart().await;
                            }
                            "verify-no-match" => me.finish(Outcome::Failed("Too many fingers didn't match. Use your password.".into())).await,
                            "verify-disconnected" => me.finish(Outcome::Failed("The fingerprint reader went away. Use your password.".into())).await,
                            _ => me.finish(Outcome::Failed("The fingerprint reader couldn't check your finger. Use your password.".into())).await,
                        }
                    });
                }
                None
            });
            *this.state.signal.borrow_mut() = Some(id);
            if dev.call_future("VerifyStart", Some(&("any",).to_variant()), gio::DBusCallFlags::NONE, TIMEOUT).await.is_err() {
                return this.finish(Outcome::Failed("Couldn't use the fingerprint reader. Use your password.".into())).await;
            }
            if let Some(r) = this.state.reader.as_ref().filter(|_| !this.over()) {
                r(Reader::Listening);
            }
        });
        v
    }

    async fn restart(&self) {
        let dev = self.state.device.borrow().clone();
        if let Some(dev) = dev {
            let _ = dev.call_future("VerifyStop", None, gio::DBusCallFlags::NONE, TIMEOUT).await;
            if !self.over() && dev.call_future("VerifyStart", Some(&("any",).to_variant()), gio::DBusCallFlags::NONE, TIMEOUT).await.is_err() {
                self.finish(Outcome::Failed("Couldn't use the fingerprint reader. Use your password.".into())).await;
            }
        }
    }

    /// Stop waiting for a finger and let the reader go.
    pub fn cancel(&self) {
        self.state.cancelled.set(true);
        let this = self.clone();
        glib::spawn_future_local(async move { this.finish(Outcome::Cancelled).await });
    }

    pub fn running(&self) -> bool {
        !self.over()
    }

    fn over(&self) -> bool {
        self.state.done.get() || self.state.cancelled.get()
    }

    async fn release(&self) {
        let dev = self.state.device.borrow_mut().take();
        if let Some(dev) = dev {
            if let Some(id) = self.state.signal.borrow_mut().take() {
                dev.disconnect(id);
            }
            let _ = dev.call_future("VerifyStop", None, gio::DBusCallFlags::NONE, TIMEOUT).await;
            let _ = dev.call_future("Release", None, gio::DBusCallFlags::NONE, TIMEOUT).await;
            held(-1);
        }
    }

    async fn finish(&self, outcome: Outcome) {
        if self.state.done.replace(true) {
            return;
        }
        // A match or a failure that came in after a cancel isn't acted on.
        let outcome = if self.state.cancelled.get() { Outcome::Cancelled } else { outcome };
        self.release().await;
        if let Some(f) = self.state.on_done.borrow_mut().take() {
            f(outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_fprintd_itself_reports_a_finger() {
        assert!(super::from_fprintd(Some(":1.7"), Some(":1.7"), "VerifyStatus"));
        assert!(!super::from_fprintd(Some(":1.9"), Some(":1.7"), "VerifyStatus"));
        // fprintd restarting: no owner to compare with.
        assert!(!super::from_fprintd(Some(":1.9"), None, "VerifyStatus"));
        assert!(!super::from_fprintd(None, None, "VerifyStatus"));
        assert!(!super::from_fprintd(Some(":1.7"), Some(":1.7"), "VerifyFingerSelected"));
    }

    use super::*;

    #[test]
    fn only_definite_errors_say_no_reader() {
        let remote = |name: &str| status_of(&gio::DBusError::new_for_dbus_error(name, "x"));
        assert_eq!(remote("net.reactivated.Fprint.Error.NoEnrolledPrints"), Status::NotEnrolled);
        assert_eq!(remote("net.reactivated.Fprint.Error.NoSuchDevice"), Status::NoReader);
        assert_eq!(remote("org.freedesktop.DBus.Error.ServiceUnknown"), Status::NoReader);
        // fprintd restarting, or a timeout: the Show button stays behind the reader.
        assert_eq!(remote("org.freedesktop.DBus.Error.NoReply"), Status::NoAnswer);
        assert_eq!(remote("net.reactivated.Fprint.Error.PermissionDenied"), Status::NoAnswer);
        assert_eq!(status_of(&glib::Error::new(gio::IOErrorEnum::TimedOut, "x")), Status::NoAnswer);
        assert!(in_use(&gio::DBusError::new_for_dbus_error("net.reactivated.Fprint.Error.AlreadyInUse", "Device was already claimed")));
        assert!(!in_use(&gio::DBusError::new_for_dbus_error("net.reactivated.Fprint.Error.PermissionDenied", "x")));
        assert_eq!(reason("Another app is using the fingerprint reader. Use your password, or try again."), "Another app is using the fingerprint reader.");
    }
}
