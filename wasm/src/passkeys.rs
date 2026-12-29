//! Passkeys signed in with and made by the extension itself, from its own accounts, where the person turned that on
//! (DESIGN "Passkeys in the browser"; the desktop apps answer a paired browser, linux/src/native.rs). `request` is what
//! extension/passkeys.js made of the page's call, and `page` the address the browser reported for it, never the page's
//! word; where that's a frame of another origin than the tab's page, the background puts that page's address in `top`.
//! The background asks the person between `rows` and `sign` or `make`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use plaintext_client::plaintext_core::api::{Hex, safe_text};
use plaintext_client::plaintext_core::crypto::{framed_client_data, sha256};
use plaintext_client::plaintext_core::item::{Item, Passkey};
use plaintext_client::plaintext_core::passkey::{self, Framed, bytes, framed, prf_results, prf_salts, registration_parts, relying_party};
use plaintext_client::plaintext_core::{self as core};
use plaintext_client::{AsyncTransport, Error, NewPasskey, PasskeyPlace, Session, now_ms, order_passkey_places};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

use crate::extension::{Account, find, js_err, parse, writable};

fn b64(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

fn refused(why: &str) -> Error {
    Error::Refused(why.into())
}

/// A call checked as the browser would, or refused: then the browser's own prompt answers it.
struct Request {
    /// A new passkey, not a sign-in.
    create: bool,
    rp_id: String,
    origin: String,
    /// The page around the frame that asks, when that's another site's.
    framed: Option<Framed>,
    challenge: Vec<u8>,
    /// Sign-in: the passkeys the site takes (none: any of yours for it). New passkey: the ones it has already.
    ids: Vec<Vec<u8>>,
    user_handle: Vec<u8>,
    user_name: String,
    rp_name: String,
}

fn request(r: &Value, page: &str) -> Result<Request, Error> {
    let malformed = || refused("That passkey request is malformed.");
    let create = r["rp"].is_object();
    let rp_id = if create { &r["rp"]["id"] } else { &r["rpId"] }.as_str().unwrap_or_default();
    let (rp_id, origin) = relying_party(rp_id, page).ok_or_else(|| refused("This page can't use passkeys for that site."))?;
    let framed = match &r["top"] {
        Value::Null => None,
        top => Some(framed(page, top.as_str().unwrap_or_default()).ok_or_else(|| refused("This page can't use passkeys for that site."))?),
    };
    let challenge = bytes(&r["challenge"]).filter(|c| !c.is_empty() && c.len() <= 1024).ok_or_else(malformed)?;
    // One that doesn't read fails it all: an allow list without it would allow every passkey for the site.
    let ids = match &r[if create { "exclude" } else { "allow" }] {
        Value::Null => vec![],
        Value::Array(a) => a.iter().map(bytes).collect::<Option<_>>().ok_or_else(malformed)?,
        _ => return Err(malformed()),
    };
    let text = |v: &Value| safe_text(v.as_str().unwrap_or_default(), 256, false);
    let mut out = Request { create, rp_id, origin, framed, challenge, ids, user_handle: vec![], user_name: String::new(), rp_name: String::new() };
    if create {
        out.user_handle = bytes(&r["user"]["id"]).filter(|u| !u.is_empty() && u.len() <= 64).ok_or_else(malformed)?;
        out.user_name = Some(text(&r["user"]["name"])).filter(|n| !n.is_empty()).unwrap_or_else(|| text(&r["user"]["displayName"]));
        out.rp_name = text(&r["rp"]["name"]);
        // ES256 only (core::passkey), and a site that asks for a security key gets the browser's prompt.
        if !r["algs"].as_array().is_some_and(|a| a.iter().any(|x| x.as_i64() == Some(-7))) || r["attachment"] == "cross-platform" {
            return Err(refused("Plaintext can't make the kind of passkey this site asks for."));
        }
    }
    Ok(out)
}

/// What the prompt says: `{site, user}`, the user as the site names a new passkey's, and for a frame of another origin
/// than the page's `framed: {site, top}`, the host of each.
pub fn asked(r: &Value, page: &str) -> Result<Value, Error> {
    let q = request(r, page)?;
    let framed = q.framed.map(|f| json!({ "site": f.site, "top": f.top }));
    Ok(json!({ "site": q.rp_id, "user": safe_text(&q.user_name, 60, false), "framed": framed }))
}

/// The passkeys that can answer a sign-in, or for a new passkey those the site has already (`excludeCredentials`):
/// `[{vault, id, title, user, credential}]`, never a key.
pub fn rows<T: AsyncTransport>(s: &Session<T>, r: &Value, page: &str) -> Result<Vec<Value>, Error> {
    let q = request(r, page)?;
    let fits = |p: &Passkey| p.rp_id == q.rp_id && (q.ids.contains(&p.credential_id.0) || (!q.create && q.ids.is_empty()));
    let row = |v: &Hex, i: &Hex, it: &Item, p: &Passkey| json!({ "vault": v.to_string(), "id": i.to_string(), "title": safe_text(&it.title, 60, false), "user": safe_text(&p.user_name, 60, false), "credential": b64(&p.credential_id.0) });
    let items = s.vaults.iter().flat_map(|(v, x)| x.items().map(move |(i, it)| (v, i, it))).filter(|(_, _, it)| !it.archived);
    Ok(items.flat_map(|(v, i, it)| it.passkeys.iter().filter(|p| fits(p)).map(move |p| row(v, i, it, p))).collect())
}

/// An item's passkeys the page at `page` could ask for, for the list under its login field: `[{credential, user, rp}]`,
/// never a key.
pub fn on(it: &Item, page: &str) -> Vec<Value> {
    let fits = it.passkeys.iter().filter(|p| relying_party(&p.rp_id, page).is_some());
    fits.map(|p| json!({ "credential": b64(&p.credential_id.0), "user": safe_text(&p.user_name, 60, false), "rp": p.rp_id })).collect()
}

/// Sign in with the passkey `credential` (as `rows` gave it) of an item: the answer passkeys.js builds the page's
/// credential from. As the apps' `passkey_assert`: one that keeps a sign count (some imported ones do) counts on from
/// the server's copy and is saved with it, and fails when that can't be; the others change nothing.
pub async fn sign<T: AsyncTransport>(s: &mut Session<T>, r: &Value, page: &str, vault: &str, id: &str, credential: &str) -> Result<Value, Error> {
    let q = request(r, page)?;
    let cred = bytes(&json!(credential)).filter(|c| !q.create && (q.ids.is_empty() || q.ids.contains(c))).ok_or_else(|| refused("The site doesn't take that passkey."))?;
    let at = |it: &Item| it.passkeys.iter().position(|p| p.credential_id.0 == cred && p.rp_id == q.rp_id).ok_or(Error::NotFound("that passkey".into()));
    let (vid, iid, it) = find(s, vault, id)?;
    let counts = it.passkeys[at(it)?].counter != 0;
    if counts {
        s.pull_async(&vid).await?;
    }
    let mut it = find(s, vault, id)?.2.clone();
    let i = at(&it)?;
    let data = q.client_data("webauthn.get");
    let (ad, sig) = passkey::assert(&mut it.passkeys[i], &sha256(&data)).map_err(|_| refused("This passkey's key can't be read."))?;
    let p = it.passkeys[i].clone();
    if counts && writable(s, &s.vaults[&vid]) {
        s.put_item_async(&vid, iid, it).await?;
    }
    let mut out = json!({ "credentialId": b64(&cred), "clientDataJSON": b64(&data), "authenticatorData": b64(&ad), "signature": b64(&sig) });
    if !p.user_handle.0.is_empty() {
        out["userHandle"] = json!(b64(&p.user_handle.0));
    }
    if let Some(r) = prf_results(&outputs(&p, &prf_salts(&r["prf"], &cred))) {
        out["prf"] = json!({ "results": r });
    }
    Ok(out)
}

/// The passkey's PRF output for each salt: all of them, or none.
fn outputs(p: &Passkey, salts: &[Vec<u8>]) -> Vec<Vec<u8>> {
    salts.iter().map(|s| Some(p.prf(s.as_slice().try_into().ok()?)?.to_vec())).collect::<Option<_>>().unwrap_or_default()
}

impl Request {
    fn client_data(&self, kind: &str) -> Vec<u8> {
        framed_client_data(kind, &self.challenge, &self.origin, self.framed.as_ref().map(|f| f.origin.as_str()))
    }

    fn new_passkey(&self) -> NewPasskey<'_> {
        NewPasskey { rp_id: &self.rp_id, rp_name: &self.rp_name, user_handle: &self.user_handle, user_name: &self.user_name }
    }
}

/// Where a new passkey can go in this account (`Session::passkey_places`), as JSON rows for `passkey_order`.
pub fn places<T: AsyncTransport>(s: &Session<T>, r: &Value, page: &str, query: &str) -> Result<Vec<PasskeyPlace>, Error> {
    Ok(s.passkey_places(&request(r, page)?.new_passkey(), query))
}

/// The login `place` says (one of `places`, as it was listed), or none for a new one, as the server has it now
/// (`Session::passkey_target_async`). A refusal changes nothing in `s` but what it pulled.
pub async fn target<T: AsyncTransport>(s: &mut Session<T>, r: &Value, page: &str, place: &PasskeyPlace) -> Result<Option<(Hex, Item)>, Error> {
    let q = request(r, page)?;
    let id = |s: &str| s.parse::<Hex>().map_err(|_| refused("That passkey request is malformed."));
    let iid = if place.item.is_empty() { None } else { Some(id(&place.item)?) };
    Ok(iid.zip(s.passkey_target_async(&q.new_passkey(), &id(&place.vault)?, iid.as_ref(), &place.others, place.picked).await?))
}

/// Make a passkey and save it in the vault `vault`, in what `target` gave. It reached the server when this gives an
/// answer. After an error it may still wait in `s` to be sent, and the site never heard of it: the caller drops `s` and
/// opens the account again from the copies it kept.
pub async fn make<T: AsyncTransport>(s: &mut Session<T>, r: &Value, page: &str, vault: &str, target: Option<(Hex, Item)>) -> Result<Value, Error> {
    let q = request(r, page)?;
    if !q.create {
        return Err(refused("That passkey request is malformed."));
    }
    let vid = vault.parse::<Hex>().map_err(|_| refused("That passkey request is malformed."))?;
    let mut p = passkey::new(&q.rp_id, &q.user_handle, &q.user_name, now_ms());
    if !q.rp_name.is_empty() {
        p.extra.insert("rp_name".into(), q.rp_name.clone().into());
    }
    let bad = |_| refused("Plaintext couldn't make a passkey.");
    let attestation = passkey::attestation(&p).map_err(bad)?;
    let (ad, spki) = registration_parts(&attestation).ok_or(passkey::BadKey).map_err(bad)?;
    match target {
        Some((iid, mut it)) => {
            // Without a new version, as the apps' `passkey_register`.
            it.passkeys.push(p.clone());
            s.put_item_async(&vid, iid, it).await?;
        }
        None => {
            let title = q.new_passkey().title().to_string();
            let it = Item { kind: "login".into(), title, username: q.user_name.clone(), urls: vec![format!("https://{}", q.rp_id)], passkeys: vec![p.clone()], created: now_ms(), updated: now_ms(), ..Item::default() };
            s.put_new_async(&vid, core::new_item_id(), it).await?;
        }
    }
    let mut out = json!({
        "credentialId": b64(&p.credential_id.0), "clientDataJSON": b64(&q.client_data("webauthn.create")), "attestationObject": b64(&attestation),
        "authenticatorData": b64(&ad), "publicKey": b64(&spki), "publicKeyAlgorithm": -7, "transports": ["internal"],
    });
    if r["prf"].is_object() {
        out["prf"] = json!({ "enabled": true });
        if let Some(r) = prf_results(&outputs(&p, &prf_salts(&r["prf"], &[]))) {
            out["prf"]["results"] = r;
        }
    }
    Ok(out)
}

/// See `asked`, as JSON.
#[wasm_bindgen(js_name = passkeyAsked)]
pub fn passkey_asked(request: String, page: String) -> Result<String, JsValue> {
    asked(&parse(&request)?, &page).map(|v| v.to_string()).map_err(js_err)
}

/// Every account's places (`Account::passkey_places`, each with its `account`) in the order to list them, one picked
/// (`order_passkey_places`), JSON both ways.
#[wasm_bindgen(js_name = passkeyOrder)]
pub fn passkey_order(places: String) -> Result<String, JsValue> {
    let places = serde_json::from_str(&places).map_err(|_| js_err(refused("That passkey request is malformed.")))?;
    Ok(json!(order_passkey_places(places)).to_string())
}

#[wasm_bindgen]
impl Account {
    /// See `rows`, as JSON.
    #[wasm_bindgen(js_name = passkeyRows)]
    pub fn passkey_rows(&self, request: String, page: String) -> Result<String, JsValue> {
        let r = parse(&request)?;
        self.with(|s| rows(s, &r, &page).map(|v| Value::from(v).to_string()))?.map_err(js_err)
    }

    /// See `places`, as JSON.
    #[wasm_bindgen(js_name = passkeyPlaces)]
    pub fn passkey_places(&self, request: String, page: String, query: String) -> Result<String, JsValue> {
        let r = parse(&request)?;
        self.with(|s| places(s, &r, &page, &query).map(|v| json!(v).to_string()))?.map_err(js_err)
    }

    /// See `sign`, as JSON.
    #[wasm_bindgen(js_name = passkeySign)]
    pub async fn passkey_sign(&self, request: String, page: String, vault: String, id: String, credential: String) -> Result<String, JsValue> {
        let r = parse(&request)?;
        let mut s = self.take()?;
        let out = sign(&mut s, &r, &page, &vault, &id, &credential).await;
        self.put_back(s);
        out.map(|v| v.to_string()).map_err(js_err)
    }

    /// See `make`, as JSON, in `place` (JSON, one of `passkeyOrder`'s). An error named `place` says that place won't do
    /// any more: nothing was made, and the account stays as it is.
    #[wasm_bindgen(js_name = passkeyMake)]
    pub async fn passkey_make(&self, request: String, page: String, place: String) -> Result<String, JsValue> {
        let r = parse(&request)?;
        let place: PasskeyPlace = serde_json::from_str(&place).map_err(|_| js_err(refused("That passkey request is malformed.")))?;
        let mut s = self.take()?;
        let out = match target(&mut s, &r, &page, &place).await {
            Ok(t) => make(&mut s, &r, &page, &place.vault, t).await,
            Err(Error::Refused(why)) => {
                self.put_back(s);
                let e = js_sys::Error::new(&why);
                e.set_name("place");
                return Err(e.into());
            }
            Err(e) => Err(e),
        };
        self.put_back(s);
        out.map(|v| v.to_string()).map_err(js_err)
    }
}
