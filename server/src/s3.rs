//! Attachments in an S3-compatible bucket (`PLAINTEXT_S3_*`): Amazon S3, Cloudflare
//! R2, Backblaze B2, MinIO. Plain PUT, GET and DELETE of whole objects, signed
//! with AWS Signature Version 4 over `ureq`; no SDK, so the server stays one small
//! static binary. Object keys are made by the server (hex and `/` only), so the
//! path needs no escaping.

use plaintext_core::crypto::{hmac, sha256};

#[derive(Clone)]
pub struct S3 {
    pub bucket: String,
    /// `us-east-1` for Amazon if unset; `auto` for R2.
    pub region: String,
    /// `scheme://host[:port]` of a non-Amazon service, addressed path-style
    /// (`endpoint/bucket/key`). `None`: Amazon S3, `https://bucket.s3.region.amazonaws.com/key`.
    pub endpoint: Option<String>,
    pub key_id: String,
    pub secret: String,
}

// Leaves the secret out of any log line.
impl std::fmt::Debug for S3 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3").field("bucket", &self.bucket).field("region", &self.region).field("endpoint", &self.endpoint).field("key_id", &self.key_id).finish_non_exhaustive()
    }
}

impl S3 {
    /// The bucket from `PLAINTEXT_S3_*` (`env` reads one, empty as unset), or
    /// `None` without `PLAINTEXT_S3_BUCKET`: attachments stay in the database.
    pub fn from_env(env: impl Fn(&str) -> Option<String>) -> Result<Option<S3>, String> {
        let Some(bucket) = env("PLAINTEXT_S3_BUCKET") else {
            return Ok(None);
        };
        let need = |k: &str| env(k).ok_or(format!("PLAINTEXT_S3_BUCKET needs {k} too"));
        let s3 = S3 {
            bucket,
            region: env("PLAINTEXT_S3_REGION").unwrap_or_else(|| "us-east-1".into()),
            endpoint: env("PLAINTEXT_S3_ENDPOINT").map(|e| e.trim_end_matches('/').to_string()),
            key_id: need("PLAINTEXT_S3_ACCESS_KEY_ID")?,
            secret: need("PLAINTEXT_S3_SECRET_ACCESS_KEY")?,
        };
        if !s3.bucket.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.') {
            return Err("PLAINTEXT_S3_BUCKET is a bucket name: lowercase letters, digits, dots and hyphens".into());
        }
        if s3.endpoint.as_ref().is_some_and(|e| !matches!(e.split_once("://"), Some(("http" | "https", h)) if !h.is_empty() && !h.contains('/'))) {
            return Err("PLAINTEXT_S3_ENDPOINT is scheme://host[:port], with nothing after it".into());
        }
        // Amazon's certificate for `*.s3.region.amazonaws.com` covers no dotted bucket name.
        if s3.endpoint.is_none() && s3.bucket.contains('.') {
            return Err("PLAINTEXT_S3_BUCKET can't contain dots on Amazon S3: name a bucket without them".into());
        }
        Ok(Some(s3))
    }

    pub fn put(&self, key: &str, body: &[u8]) -> Result<(), String> {
        match self.send("PUT", key, body)? {
            (200, _) => Ok(()),
            (s, b) => Err(fail("PUT", s, &b)),
        }
    }

    /// `None`: there's no such object (but the bucket is there).
    pub fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        match self.send("GET", key, &[])? {
            (200, b) => Ok(Some(b)),
            (404, b) if no_such_key(&b) => Ok(None),
            (s, b) => Err(fail("GET", s, &b)),
        }
    }

    /// Deleting an object that isn't there succeeds too, but not when the bucket isn't.
    pub fn delete(&self, key: &str) -> Result<(), String> {
        match self.send("DELETE", key, &[])? {
            (200 | 204, _) => Ok(()),
            (404, b) if no_such_key(&b) => Ok(()),
            (s, b) => Err(fail("DELETE", s, &b)),
        }
    }

    fn send(&self, method: &str, key: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
        let (base, host, path) = match &self.endpoint {
            Some(e) => (e.clone(), e.split_once("://").map_or(e.as_str(), |(_, h)| h).to_string(), format!("/{}/{key}", self.bucket)),
            None => {
                let host = format!("{}.s3.{}.amazonaws.com", self.bucket, self.region);
                (format!("https://{host}"), host, format!("/{key}"))
            }
        };
        let (date, auth, hash) = self.sign(method, &host, &path, body, now());
        // A whole attachment (up to 64 MiB) each way.
        let web: ureq::Agent = ureq::Agent::config_builder().tls_config(crate::tls()).timeout_global(Some(std::time::Duration::from_secs(300))).http_status_as_error(false).max_redirects(0).build().into();
        let url = format!("{base}{path}");
        let headers = [("host", &host), ("x-amz-date", &date), ("x-amz-content-sha256", &hash), ("authorization", &auth)];
        fn with<B>(r: ureq::RequestBuilder<B>, headers: &[(&str, &String)]) -> ureq::RequestBuilder<B> {
            headers.iter().fold(r, |r, (k, v)| r.header(*k, *v))
        }
        let res = match method {
            "PUT" => with(web.put(&url), &headers).send(body),
            "GET" => with(web.get(&url), &headers).call(),
            _ => with(web.delete(&url), &headers).call(),
        };
        let mut res = res.map_err(|e| format!("S3 {method}: {e}"))?;
        let status = res.status().as_u16();
        let out = res.body_mut().with_config().limit(crate::MAX_FILE as u64 + 1).read_to_vec().map_err(|e| format!("S3 {method}: {e}"))?;
        Ok((status, out))
    }

    /// The `x-amz-date`, `authorization` and `x-amz-content-sha256` headers for a
    /// request at `t` (seconds since 1970) signing only those and `host`.
    fn sign(&self, method: &str, host: &str, path: &str, body: &[u8], t: u64) -> (String, String, String) {
        let date = amz_date(t);
        let day = &date[..8];
        let hash = hex::encode(sha256(body));
        let canonical = format!("{method}\n{path}\n\nhost:{host}\nx-amz-content-sha256:{hash}\nx-amz-date:{date}\n\nhost;x-amz-content-sha256;x-amz-date\n{hash}");
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let to_sign = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", hex::encode(sha256(canonical.as_bytes())));
        let mut k = hmac(format!("AWS4{}", self.secret).as_bytes(), day.as_bytes());
        for part in [self.region.as_str(), "s3", "aws4_request"] {
            k = hmac(&k, part.as_bytes());
        }
        let sig = hex::encode(hmac(&k, to_sign.as_bytes()));
        (date.clone(), format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={sig}", self.key_id), hash)
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A 404 for the object, not for the bucket (`NoSuchBucket`) or a wrong endpoint.
fn no_such_key(body: &[u8]) -> bool {
    body.windows(15).any(|w| w == b"<Code>NoSuchKey")
}

/// The error's `<Code>` alone (its body also carries a request id that differs
/// every time), so `sweep` logs a lasting failure once.
fn fail(method: &str, status: u16, body: &[u8]) -> String {
    let body = String::from_utf8_lossy(body);
    let code = body.split_once("<Code>").and_then(|(_, r)| r.split_once("</Code>")).map_or("", |(c, _)| c);
    format!("S3 {method} answered {status} {}", code.chars().take(100).collect::<String>())
}

/// `YYYYMMDDTHHMMSSZ` in UTC (Howard Hinnant's days-to-civil).
fn amz_date(t: u64) -> String {
    let (days, s) = ((t / 86400) as i64, t % 86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    /// Signatures as botocore's S3SigV4Auth makes them for the same requests.
    #[test]
    fn signs_like_aws() {
        assert_eq!(super::amz_date(0), "19700101T000000Z");
        assert_eq!(super::amz_date(1_709_164_800), "20240229T000000Z");
        assert_eq!(super::amz_date(1_764_892_799), "20251204T235959Z");
        let s3 = |region: &str| super::S3 {
            bucket: "plaintext-files".into(),
            region: region.into(),
            endpoint: None,
            key_id: "AKIDEXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
        };
        let t = 1_796_375_644;
        let (date, auth, _) = s3("eu-central-1").sign("PUT", "plaintext-files.s3.eu-central-1.amazonaws.com", "/ab/cd-01", b"sealed bytes", t);
        assert_eq!(date, "20261204T091404Z");
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261204/eu-central-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature=cb751eddbff5c4bad7001dd1f77c78c79c31f9c465d27c26813e7e918f1c4eea"
        );
        let (_, auth, _) = s3("auto").sign("GET", "127.0.0.1:9000", "/bucket/ab/cd-01", b"", t);
        assert!(auth.ends_with(
            "/20261204/auto/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature=55b0a725f324b80dcc37d21375af82203efecbecc5b58b149cf294f953fc18dd"
        ));
    }

    /// A round trip through a real bucket, with `PLAINTEXT_S3_*` set as for the server:
    /// `cargo test -p plaintext-server live_bucket -- --ignored`.
    #[test]
    #[ignore]
    fn live_bucket() {
        let s3 = super::S3::from_env(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap().expect("PLAINTEXT_S3_BUCKET");
        let key = format!("test/{}", hex::encode(plaintext_core::crypto::random::<8>()));
        s3.put(&key, b"sealed bytes").unwrap();
        assert_eq!(s3.get(&key).unwrap().as_deref(), Some(&b"sealed bytes"[..]));
        // Past ureq's default 10 MB limit on a body it reads.
        let big = vec![7u8; 12 << 20];
        s3.put(&key, &big).unwrap();
        assert_eq!(s3.get(&key).unwrap().map(|b| b == big), Some(true));
        s3.delete(&key).unwrap();
        assert_eq!(s3.get(&key).unwrap(), None);
        s3.delete(&key).unwrap();
    }
}
