//! *Unlock with a PIN* (DESIGN "Unlocking with a PIN"). A PIN is short enough to guess, so what it opens never reaches the
//! disk: the open accounts' sessions, sealed under it in memory, gone when the app or the browser closes and after `TRIES`
//! wrong ones. What stays on the device is the PIN itself sealed under the Account Key, which nobody can guess at: it seals
//! the sessions again after the next unlock with the password.

use zeroize::Zeroizing;

use crate::Error;
use crate::crypto::{self, Id, Key, ad};

/// Wrong PINs in a row before the sealed sessions go and only the password unlocks.
pub const TRIES: u32 = 5;
const MIN: usize = 6;
const MAX: usize = 12;

/// Why this can't be a PIN, or None when it can.
pub fn refused(pin: &str) -> Option<&'static str> {
    if !(MIN..=MAX).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
        return Some(/* i18n */ "A PIN is 6 to 12 digits.");
    }
    // 000000, 123456, 654321: what someone with five tries starts with.
    let step = |w: &[u8]| i16::from(w[1]) - i16::from(w[0]);
    let first = step(&pin.as_bytes()[..2]);
    if first.abs() <= 1 && pin.as_bytes().windows(2).all(|w| step(w) == first) {
        return Some(/* i18n */ "That PIN is too easy to guess. Pick another one.");
    }
    None
}

/// The PIN as this device keeps it for account `id`, always the same length, so it doesn't say how many digits.
pub fn keep(id: &Id, account_key: &Key, pin: &str) -> Vec<u8> {
    crypto::seal(account_key, &ad("pin", &[id]), Zeroizing::new(format!("{pin:<MAX$}")).as_bytes())
}

/// The PIN `keep` sealed; None for another account's, or a damaged one.
pub fn kept(id: &Id, account_key: &Key, blob: &[u8]) -> Option<Zeroizing<String>> {
    let raw = crypto::open(account_key, &ad("pin", &[id]), blob).ok()?;
    let pin = std::str::from_utf8(&raw).ok()?.trim_end();
    refused(pin).is_none().then(|| Zeroizing::new(pin.to_string()))
}

/// Sessions (however the app writes them) for as long as the app runs: only ever in memory.
pub fn seal(pin: &str, sessions: &[u8]) -> Vec<u8> {
    let salt: [u8; 16] = crypto::random();
    [&salt[..], &crypto::seal(&crypto::stretch(pin, &salt), &ad("pin-sessions", &[]), sessions)].concat()
}

/// `Tampered` means the wrong PIN.
pub fn open(pin: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let (salt, sealed) = blob.split_at_checked(16).ok_or(Error::Tampered)?;
    crypto::open(&crypto::stretch(pin, salt), &ad("pin-sessions", &[]), sealed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins() {
        for ok in ["902134", "112233", "135791", "123457", "000001", "902134902134"] {
            assert_eq!(refused(ok), None, "{ok}");
        }
        for bad in ["", "12345", "1234567890123", "12345a", "90 213", "٩٠٢١٣٤", "000000", "123456", "987654", "99999999"] {
            assert!(refused(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn only_the_account_key_shows_the_kept_pin() {
        let (id, key) = ([1; 16], Zeroizing::new([2; 32]));
        let blob = keep(&id, &key, "902134");
        assert_eq!(kept(&id, &key, &blob).unwrap().as_str(), "902134");
        assert_eq!(blob.len(), keep(&id, &key, "902134902134").len(), "its length says nothing");
        assert!(kept(&[3; 16], &key, &blob).is_none() && kept(&id, &Zeroizing::new([3; 32]), &blob).is_none());
    }

    #[test]
    fn only_the_pin_opens_the_sessions() {
        let blob = seal("902134", b"sessions");
        assert_eq!(&open("902134", &blob).unwrap()[..], b"sessions");
        assert_eq!(open("902135", &blob).unwrap_err(), Error::Tampered);
        assert_eq!(open("902134", &blob[..10]).unwrap_err(), Error::Tampered);
    }
}
