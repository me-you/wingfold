//! Sessions in a cookie, and password hashing: the same format as the TypeScript
//! server's (`@wingfold/kit`'s `session()`), so the two can read each other's cookies.
//!
//! ```ignore
//! // src/auth.rs
//! pub static AUTH: LazyLock<Sessions<User>> = LazyLock::new(|| Sessions::new(&crate::env().SESSION_SECRET));
//! // a load / action / endpoint
//! let user = AUTH.require(ctx)?;            // 401 without a session
//! AUTH.set(ctx, &User { id: 1, name: "ada".into() })?;   // signed in
//! AUTH.destroy(ctx);                        // signed out
//! ```
//!
//! The cookie holds the data itself, encrypted and authenticated (AES-256-GCM,
//! a key from the secret with HKDF-SHA-256): the browser can neither read nor
//! change it. The expiry is inside too, so an old copy is refused. Several
//! secrets: the first encrypts, all decrypt (rotation). About 4 KB fits.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::{error, redirect, CookieOptions, Ctx, Error, Result, SameSite};

fn key_of(secret: &str) -> Aes256Gcm {
    let hk = hkdf::Hkdf::<sha2::Sha256>::new(Some(b"wf-session"), secret.as_bytes());
    let mut k = [0u8; 32];
    hk.expand(b"aes-256-gcm", &mut k).expect("32 bytes");
    Aes256Gcm::new(&k.into())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `{ d: value, e: expiry }` → iv + ciphertext, base64url (as `seal` of @wingfold/kit).
pub fn seal<T: Serialize + ?Sized>(value: &T, secret: &str, max_age: i64) -> Result<String> {
    let mut iv = [0u8; 12];
    getrandom::getrandom(&mut iv).map_err(|e| Error::Other(e.to_string().into()))?;
    let body = serde_json::to_vec(&serde_json::json!({ "d": value, "e": now() + max_age }))?;
    let ct = key_of(secret)
        .encrypt(Nonce::from_slice(&iv), body.as_ref())
        .map_err(|_| Error::Other("encrypt".into()))?;
    let mut out = iv.to_vec();
    out.extend(ct);
    Ok(URL_SAFE_NO_PAD.encode(out))
}

/// The value, or None (not ours, changed, expired).
pub fn unseal<T: DeserializeOwned>(token: &str, secrets: &[String]) -> Option<T> {
    let raw = URL_SAFE_NO_PAD.decode(token.trim_end_matches('=')).ok()?;
    if raw.len() < 12 + 16 {
        return None;
    }
    for s in secrets {
        if let Ok(plain) = key_of(s).decrypt(Nonce::from_slice(&raw[..12]), &raw[12..]) {
            let v: serde_json::Value = serde_json::from_slice(&plain).ok()?;
            if v["e"].as_f64()? <= now() as f64 {
                return None;
            }
            return serde_json::from_value(v["d"].clone()).ok();
        }
    }
    None
}

/// Sessions of data `T` in a cookie.
pub struct Sessions<T> {
    secrets: Vec<String>,
    cookie: String,
    max_age: i64,
    same_site: SameSite,
    _t: std::marker::PhantomData<fn() -> T>,
}

impl<T: Serialize + DeserializeOwned> Sessions<T> {
    /// `secret`: at least 32 characters (a random value from an environment variable).
    pub fn new(secret: &str) -> Self {
        Self::with_secrets(vec![secret.to_string()])
    }
    /// Several secrets: the first encrypts, all decrypt (to change the secret without signing everyone out).
    pub fn with_secrets(secrets: Vec<String>) -> Self {
        assert!(
            !secrets.is_empty() && secrets.iter().all(|s| s.chars().count() >= 32),
            "session: the secret must be at least 32 characters (pass a random value in an environment variable)"
        );
        Sessions {
            secrets,
            cookie: "wf_session".into(),
            max_age: 7 * 24 * 3600,
            same_site: SameSite::Lax,
            _t: std::marker::PhantomData,
        }
    }
    /// The cookie's name (default `wf_session`).
    pub fn cookie(mut self, name: &str) -> Self {
        self.cookie = name.into();
        self
    }
    /// Seconds it lasts (default 7 days).
    pub fn max_age(mut self, secs: i64) -> Self {
        self.max_age = secs;
        self
    }
    pub fn same_site(mut self, s: SameSite) -> Self {
        self.same_site = s;
        self
    }

    /// The signed-in data, or None.
    pub fn read(&self, ctx: &mut Ctx) -> Option<T> {
        let token = ctx.cookies().get(&self.cookie)?.to_string();
        unseal(&token, &self.secrets)
    }
    /// The data, or 401.
    pub fn require(&self, ctx: &mut Ctx) -> Result<T> {
        self.read(ctx).ok_or_else(|| error(401, "Login required"))
    }
    /// The data, or to `to` (a login page) with 303.
    pub fn require_or_redirect(&self, ctx: &mut Ctx, to: &str) -> Result<T> {
        self.read(ctx).ok_or_else(|| redirect(303, to))
    }
    /// Starts (or replaces) the session: the cookie goes with the response.
    pub fn set(&self, ctx: &mut Ctx, data: &T) -> Result<()> {
        let token = seal(data, &self.secrets[0], self.max_age)?;
        if token.len() > 4000 {
            return Err(Error::Other("session: the data is too large (a cookie holds about 4 KB; store only an id or similar)".into()));
        }
        let o = CookieOptions {
            max_age: Some(self.max_age),
            same_site: self.same_site,
            ..Default::default()
        };
        ctx.cookies().set(&self.cookie, &token, o);
        Ok(())
    }
    /// Renews the expiry (call it from a hook for sessions that last while in use).
    pub fn touch(&self, ctx: &mut Ctx) -> Result<()> {
        match self.read(ctx) {
            Some(d) => self.set(ctx, &d),
            None => Ok(()),
        }
    }
    /// Ends it: deletes the cookie.
    pub fn destroy(&self, ctx: &mut Ctx) {
        ctx.cookies().delete(&self.cookie, CookieOptions::default());
    }
}

const ITERATIONS: u32 = 600_000;

/// PBKDF2-SHA-256 (600,000 rounds, a random salt): `pbkdf2$600000$<salt>$<hash>` (as @wingfold/kit's `hashPassword`).
pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).expect("random");
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), &salt, ITERATIONS, &mut out);
    format!(
        "pbkdf2${ITERATIONS}${}${}",
        URL_SAFE_NO_PAD.encode(salt),
        URL_SAFE_NO_PAD.encode(out)
    )
}

/// Whether `password` is the one `hash_password` made `stored` from (compared in constant time).
pub fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    let [kind, n, salt, hash] = parts[..] else {
        return false;
    };
    let (Ok(n), Ok(salt), Ok(hash)) = (
        n.parse::<u32>(),
        URL_SAFE_NO_PAD.decode(salt),
        URL_SAFE_NO_PAD.decode(hash),
    ) else {
        return false;
    };
    if kind != "pbkdf2" || n == 0 {
        return false;
    }
    let mut got = vec![0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), &salt, n, &mut got);
    let mut diff = (got.len() ^ hash.len()) as u8;
    for (i, b) in got.iter().enumerate() {
        diff |= b ^ hash.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_and_rotates() {
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        let t = seal(&serde_json::json!({ "id": 1 }), &a, 60).unwrap();
        assert_eq!(
            unseal::<serde_json::Value>(&t, &[b.clone(), a.clone()]).unwrap()["id"],
            1
        );
        assert!(unseal::<serde_json::Value>(&t, &[b]).is_none());
        let old = seal(&1, &a, -1).unwrap();
        assert!(unseal::<i32>(&old, &[a]).is_none(), "expired");
    }

    #[test]
    fn passwords() {
        let h = hash_password("hunter2");
        assert!(verify_password("hunter2", &h));
        assert!(!verify_password("hunter3", &h));
        assert!(!verify_password("x", "nope"));
    }
}
