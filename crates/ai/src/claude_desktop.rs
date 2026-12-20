//! The Claude desktop app's own sign-in, for the AI usage page's limits when Claude Code was never signed in from
//! a terminal. The app keeps it in its config.json ("oauth:tokenCacheV2"), encrypted the way every Chromium-based
//! app does: a key in its "Local State" protected for this Windows account (DPAPI), the value sealed with AES-GCM
//! ("v10"). Pixo runs as the same account, so it can open it, as the app itself does.
//!
//! The token is only kept in memory for the one request to Anthropic's usage address: never written, never logged,
//! never renewed (an expired one is simply skipped). Store version: %LOCALAPPDATA%\Claude-Data\…; installer
//! version: %APPDATA%\Claude.

use crate::util::base64_decode;
use serde_json::Value;
use std::path::PathBuf;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    BCryptDecrypt, BCryptDestroyKey, BCryptGenerateSymmetricKey, CryptUnprotectData, BCRYPT_AES_GCM_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, CRYPT_INTEGER_BLOB,
};

/// A sign-in found on this PC. (No `Debug`: it holds a token.)
#[derive(Clone, Default)]
pub struct SignIn {
    pub token: String,
    pub plan: Option<String>,
}

fn folders() -> Vec<PathBuf> {
    let env = |name: &str| PathBuf::from(std::env::var_os(name).unwrap_or_default());
    let mut list: Vec<PathBuf> = std::fs::read_dir(env("LOCALAPPDATA").join("Claude-Data")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    list.push(env("APPDATA").join("Claude"));
    list
}

/// Is the desktop app signed in on this PC (without opening anything)? Instant.
pub fn present() -> bool {
    folders().iter().any(|d| d.join("config.json").is_file() && d.join("Local State").is_file())
}

/// The freshest sign-in that can read the profile (the usage needs it), or `None`. Reads two small files.
pub fn read() -> Option<SignIn> {
    let json = |path: PathBuf| std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Value>(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).ok());
    for dir in folders() {
        let (Some(cfg), Some(state)) = (json(dir.join("config.json")), json(dir.join("Local State"))) else { continue };
        let Some(sealed) = state.get("os_crypt").and_then(|o| o.get("encrypted_key")).and_then(Value::as_str).and_then(base64_decode) else { continue };
        let Some(key) = sealed.strip_prefix(b"DPAPI").filter(|rest| !rest.is_empty()).and_then(unprotect).filter(|k| k.len() == 32) else { continue };
        for name in ["oauth:tokenCacheV2", "oauth:tokenCache"] {
            let Some(raw) = cfg.get(name).and_then(Value::as_str).filter(|s| !s.is_empty()).and_then(base64_decode) else { continue };
            let Some(text) = open(&key, &raw) else {
                pixo_core::log!("ai usage: Claude desktop's sign-in not readable");
                continue;
            };
            if let Some(found) = serde_json::from_str::<Value>(&text).ok().and_then(|cache| pick(&cache, pixo_core::time::now_unix() * 1000)) {
                return Some(found);
            }
        }
    }
    None
}

/// What this Windows account protected (DPAPI), opened. `None`: not ours to open.
fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, None, None, None, 0, &mut output).ok()?;
        if output.pbData.is_null() {
            return None;
        }
        let plain = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as _)));
        Some(plain)
    }
}

/// "v10" + a 12-byte nonce + the sealed text + a 16-byte tag (AES-256-GCM). `None`: not that, or it doesn't open.
fn open(key: &[u8], raw: &[u8]) -> Option<String> {
    if raw.len() < 3 + 12 + 16 || raw[0] != b'v' || raw[1] != b'1' {
        return None;
    }
    let (nonce, sealed, tag) = (&raw[3..15], &raw[15..raw.len() - 16], &raw[raw.len() - 16..]);
    String::from_utf8(aes_gcm_open(key, nonce, sealed, tag)?).ok()
}

fn aes_gcm_open(key: &[u8], nonce: &[u8], sealed: &[u8], tag: &[u8]) -> Option<Vec<u8>> {
    let mut plain = vec![0u8; sealed.len()];
    let mut handle = BCRYPT_KEY_HANDLE::default();
    unsafe {
        BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut handle, None, key, 0).ok().ok()?;
        let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: 1,
            pbNonce: nonce.as_ptr() as *mut u8,
            cbNonce: nonce.len() as u32,
            pbTag: tag.as_ptr() as *mut u8,
            cbTag: tag.len() as u32,
            ..Default::default()
        };
        let mut done = 0u32;
        let status = BCryptDecrypt(handle, Some(sealed), Some(&info as *const _ as *const core::ffi::c_void), None, Some(&mut plain), &mut done, BCRYPT_FLAGS(0));
        let _ = BCryptDestroyKey(handle);
        status.ok().ok()?;
        plain.truncate(done as usize);
    }
    Some(plain)
}

/// The cache holds one entry per sign-in, keyed by account and scopes: the one not about to expire, with the
/// profile scope, that lasts longest. `now_ms`: unix milliseconds.
pub fn pick(cache: &Value, now_ms: i64) -> Option<SignIn> {
    let soon = now_ms + 60_000;
    cache
        .as_object()?
        .iter()
        .filter(|(key, value)| key.contains("user:profile") && value.is_object())
        .filter_map(|(_, v)| {
            let token = v.get("token").and_then(Value::as_str).filter(|t| !t.is_empty())?;
            let expires = v.get("expiresAt").and_then(Value::as_i64).unwrap_or(0);
            (expires > soon).then(|| (expires, SignIn { token: token.to_string(), plan: v.get("subscriptionType").and_then(Value::as_str).map(str::to_string) }))
        })
        .max_by_key(|(expires, _)| *expires)
        .map(|(_, sign_in)| sign_in)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap_or(0)).collect()
    }

    #[test]
    fn opens_aes_gcm() {
        // NIST's test case 14: a zero key and nonce, sixteen zero bytes sealed
        let (key, nonce) = ([0u8; 32], [0u8; 12]);
        let sealed = hex("cea7403d4d606b6e074ec5d3baf39d18");
        let tag = hex("d0d1c8a799996bf0265b98b5d48ab919");
        assert_eq!(aes_gcm_open(&key, &nonce, &sealed, &tag), Some(vec![0u8; 16]));
        let mut wrong = tag.clone();
        wrong[0] ^= 1;
        assert_eq!(aes_gcm_open(&key, &nonce, &sealed, &wrong), None, "a changed tag doesn't open");

        let mut raw = b"v10".to_vec();
        raw.extend(nonce);
        raw.extend(&sealed);
        raw.extend(&tag);
        assert_eq!(open(&key, &raw).map(|s| s.len()), Some(16));
        assert!(open(&key, b"v10short").is_none() && open(&key, &raw[1..]).is_none());
        assert!(unprotect(b"not a protected blob").is_none());
    }

    #[test]
    fn picks_the_longest_lived_profile_sign_in() {
        let now = 1_800_000_000_000i64;
        let cache = json!({
            "acct:user:inference": {"token": "no-profile", "expiresAt": now + 9_000_000},
            "acct:user:profile user:inference": {"token": "short", "expiresAt": now + 120_000, "subscriptionType": "pro"},
            "acct2:user:profile": {"token": "long", "expiresAt": now + 900_000, "subscriptionType": "max"},
            "acct3:user:profile": {"token": "expired", "expiresAt": now + 30_000},
            "acct4:user:profile": {"token": "", "expiresAt": now + 9_000_000},
            "acct5:user:profile": "not an object",
        });
        let got = pick(&cache, now).expect("one");
        assert_eq!((got.token.as_str(), got.plan.as_deref()), ("long", Some("max")));
        assert!(pick(&json!({"a:user:profile": {"token": "t", "expiresAt": now}}), now).is_none());
        assert!(pick(&json!([]), now).is_none());
    }
}
