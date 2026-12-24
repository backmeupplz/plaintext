//! Where this computer is (DESIGN "Locations and Nearby"): asked of the desktop's location portal, only when *Nearby* is
//! open or *Use my current location* is pressed, and kept nowhere but in the list or the field it was asked for.

use crate::l10n::{language, t, tf};
use crate::shortcut::{PORTAL, PORTAL_PATH, options, request_on};
use crate::ui;
use adw::prelude::*;
use futures_channel::oneshot;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const LOCATION: &str = "org.freedesktop.portal.Location";
const SESSION: &str = "org.freedesktop.portal.Session";
/// How long to wait for a position once the desktop said yes.
const PATIENCE: Duration = Duration::from_secs(30);

/// A position: degrees, and how far off it may be in meters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
    pub accuracy: f64,
}

/// How asking where this computer is stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fix {
    #[default]
    Looking,
    /// The person, or the desktop's settings, said no.
    Denied,
    /// No location service here, or it couldn't tell.
    Failed,
    Found,
}

/// One look: emptied (`take`) by whoever ends it, the answer or the list that closed.
pub type Look = Rc<RefCell<Option<oneshot::Sender<Position>>>>;

/// Where this computer is, asked once. `look` gets the way to stop it before anything is asked.
pub async fn where_am_i(look: Look) -> Result<Position, Fix> {
    let (tx, rx) = oneshot::channel();
    *look.borrow_mut() = Some(tx);
    let conn = gio::bus_get_future(gio::BusType::Session).await.map_err(|_| Fix::Failed)?;
    let token = |what: &str| format!("plaintext_{what}_{}", glib::random_int());
    let args = glib::Variant::tuple_from_iter([options_with(&[("session_handle_token", token("place").to_variant())])]);
    // This portal's CreateSession answers with the session itself, not on a Request.
    let made = conn.call_future(Some(PORTAL), PORTAL_PATH, LOCATION, "CreateSession", Some(&args), None, gio::DBusCallFlags::NONE, 30_000).await.map_err(|_| Fix::Failed)?;
    let session = made.child_value(0).get::<glib::variant::ObjectPath>().ok_or(Fix::Failed)?;
    let (at, slot) = (session.as_str().to_string(), look.clone());
    #[allow(deprecated)]
    let sub = conn.signal_subscribe(Some(PORTAL), Some(LOCATION), Some("LocationUpdated"), Some(PORTAL_PATH), None, gio::DBusSignalFlags::NONE, move |_, _, _, _, _, params| {
        if params.child_value(0).get::<glib::variant::ObjectPath>().is_some_and(|p| p.as_str() == at)
            && let Some(p) = position(&params.child_value(1))
            && let Some(tx) = slot.take()
        {
            let _ = tx.send(p);
        }
    });
    let t = token("start");
    let start = glib::Variant::tuple_from_iter([session.to_variant(), "".to_variant(), options(&t, &[])]);
    // Stopped meanwhile: nothing is asked.
    let answer = if look.borrow().is_none() { Err(Fix::Failed) } else { match request_on(&conn, LOCATION, "Start", start, &t).await {
        Ok(Some(_)) => {
            let slot = look.clone();
            glib::timeout_add_local_once(PATIENCE, move || drop(slot.take()));
            rx.await.map_err(|_| Fix::Failed)
        }
        Ok(None) => Err(Fix::Denied),
        Err(()) => Err(Fix::Failed),
    } };
    look.take();
    #[allow(deprecated)]
    conn.signal_unsubscribe(sub);
    // The desktop stops looking, and stops showing that something does.
    let _ = conn.call_future(Some(PORTAL), session.as_str(), SESSION, "Close", None, None, gio::DBusCallFlags::NONE, 5000).await;
    answer
}

/// The position in a LocationUpdated signal: None without real coordinates.
fn position(v: &glib::Variant) -> Option<Position> {
    let d = glib::VariantDict::new(Some(v));
    let n = |k: &str| d.lookup_value(k, None).and_then(|v| v.get::<f64>()).filter(|n| n.is_finite());
    Some(Position { lat: n("Latitude")?, lon: n("Longitude")?, accuracy: n("Accuracy").unwrap_or(0.0).max(0.0) })
}

/// The languages that write a comma in 1,4.
const COMMAS: [&str; 14] = ["de", "es", "fr", "id", "it", "nl", "pl", "pt-BR", "pt-PT", "ru", "sv", "tr", "uk", "vi"];

/// Meters in the app's language: "120 m", "1.4 km".
pub fn distance_text(meters: f64) -> String {
    distance_in(meters, language())
}

fn distance_in(meters: f64, language: &str) -> String {
    if meters < 999.5 { tf("{meters} m", &[("meters", &format!("{meters:.0}"))]) } else {
        let km = format!("{:.1}", meters / 1000.0);
        let km = km.strip_suffix(".0").unwrap_or(&km);
        tf("{km} km", &[("km", &if COMMAS.contains(&language) { km.replace('.', ",") } else { km.to_string() })])
    }
}

/// Opens a `location` field's value on a map: in the desktop's maps app when it has one and there are coordinates to
/// give it, else on OpenStreetMap in the browser. The button's words, which say where it goes, and its link.
pub fn map_link(value: &str) -> Option<(&'static str, String)> {
    if gio::AppInfo::default_for_uri_scheme("geo").is_some()
        && let Some(geo) = plaintext_ffi::location_link(value.to_string(), "geo".into())
    {
        return Some((t("Open in a maps app"), geo));
    }
    Some((t("Open on OpenStreetMap"), plaintext_ffi::location_link(value.to_string(), "osm".into())?))
}

/// *Use my current location* under a location's field, and what Nearby needs of it.
pub fn tools(field: &adw::EntryRow) -> adw::PreferencesRow {
    let row = adw::PreferencesRow::new();
    row.set_activatable(false);
    let v = ui::vbox(6);
    v.set_margin_start(12);
    v.set_margin_end(12);
    v.set_margin_top(8);
    v.set_margin_bottom(10);
    let here = ui::button(t("Use my current location"), &[]);
    here.set_halign(gtk::Align::Start);
    let hint = ui::label("", &["muted", "caption"]);
    v.append(&here);
    v.append(&hint);
    row.set_child(Some(&v));
    let say = {
        let hint = hint.downgrade();
        move |value: &str| {
            let placed = plaintext_ffi::location_parts(value.to_string()).lat.is_some();
            let text = if value.trim().is_empty() {
                None
            } else if placed {
                Some(t("Nearby shows this item when you’re within a kilometer of here."))
            } else {
                Some(t("An address alone doesn’t show in Nearby. Use your current location, or paste coordinates or a link from a maps app."))
            };
            hint.upgrade().into_iter().for_each(|h| ui::set_note(&h, text));
        }
    };
    say(&field.text());
    field.connect_changed(move |e| say(&e.text()));
    let (field, hint) = (field.downgrade(), hint.downgrade());
    here.connect_clicked(move |b| {
        ui::busy(b, t("Finding where you are…"));
        let (b, field, hint) = (b.downgrade(), field.clone(), hint.clone());
        glib::spawn_future_local(async move {
            let found = where_am_i(Look::default()).await;
            // The field may have been taken off meanwhile, or the editor closed.
            let (Some(b), Some(field), Some(hint)) = (b.upgrade(), field.upgrade(), hint.upgrade()) else { return };
            ui::unbusy(&b);
            match found {
                Ok(p) => field.set_text(&plaintext_ffi::location_moved(field.text().to_string(), p.lat, p.lon)),
                Err(Fix::Denied) => ui::set_note(&hint, Some(t("Plaintext can’t see where you are. Allow location for Plaintext in this device’s settings, then try again."))),
                Err(_) => ui::set_note(&hint, Some(t("Couldn’t find where you are. Check that location is turned on for this device, then try again."))),
            }
        });
    });
    row
}

/// `options` without a request's handle: CreateSession's.
fn options_with(more: &[(&str, glib::Variant)]) -> glib::Variant {
    let d = glib::VariantDict::new(None);
    more.iter().for_each(|(k, v)| d.insert_value(k, v));
    d.end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_read_as_people_write_them() {
        assert_eq!([134.2, 999.4, 1000.0, 1449.0].map(|m| distance_in(m, "en")), ["134 m", "999 m", "1 km", "1.4 km"]);
        assert_eq!(distance_in(1449.0, "de"), "1,4 km");
    }

    #[test]
    fn a_position_needs_real_coordinates() {
        let make = |lat: f64| {
            let d = glib::VariantDict::new(None);
            d.insert("Latitude", lat);
            d.insert("Longitude", 13.4132f64);
            d.insert("Accuracy", 25.0f64);
            d.end()
        };
        assert_eq!(position(&make(52.5219)), Some(Position { lat: 52.5219, lon: 13.4132, accuracy: 25.0 }));
        assert_eq!(position(&make(f64::NAN)), None);
        assert_eq!(position(&glib::VariantDict::new(None).end()), None);
    }
}
