//! Secrets (the AI keys) encrypted by Windows for this account only (DPAPI). A key file is the raw encrypted
//! blob of the key's UTF-8 text, exactly as Pixo 2 wrote it: `gemini.key`, `groq.key`, `openrouter.key` copied from
//! Pixo 2's folder open here, on the same Windows account.

use std::ffi::c_void;
use windows::core::w;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

pub fn protect(plain: &str) -> Option<Vec<u8>> {
    crypt(plain.as_bytes(), true)
}

pub fn unprotect(blob: &[u8]) -> Option<String> {
    String::from_utf8(crypt(blob, false)?).ok()
}

/// The key kept in `file` (a name inside the data folder). `None`: no file, or not one this account can open.
pub fn load_key(file: &str) -> Option<String> {
    unprotect(&std::fs::read(crate::paths::data(file)).ok()?)
}

/// Keeps `key` (trimmed) in `file`. No old copy of a key is ever kept beside it.
pub fn save_key(file: &str, key: &str) -> bool {
    let key = key.trim();
    !key.is_empty() && protect(key).is_some_and(|blob| crate::store::write_bytes(&crate::paths::data(file), &blob, false))
}

pub fn delete_key(file: &str) {
    let _ = std::fs::remove_file(crate::paths::data(file));
}

fn crypt(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: u32::try_from(data.len()).ok()?, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect {
            CryptProtectData(&input, w!("Pixo"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output).ok()?;
        }
        if output.pbData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData as *mut c_void)));
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let blob = protect("sk-or-v1-clé-🔑").expect("protect");
        assert!(!blob.windows(5).any(|w| w == b"sk-or"));
        assert_eq!(unprotect(&blob).as_deref(), Some("sk-or-v1-clé-🔑"));
        assert_eq!(unprotect(b"not a blob"), None);
        assert_eq!(unprotect(b""), None);
    }

    /// This PC's own Pixo 2 keys, when there are some: they open as they are (nothing of them is shown).
    #[test]
    fn opens_this_pcs_pixo2_keys() {
        for name in ["gemini.key", "groq.key", "openrouter.key"] {
            let Ok(blob) = std::fs::read(crate::paths::legacy_data_dir().join(name)) else { continue };
            assert!(unprotect(&blob).is_some_and(|key| key.len() > 8 && key.trim() == key), "{name}");
        }
    }

    #[test]
    fn key_files() {
        let _ = crate::test_dir("secret");
        assert_eq!(load_key("test-a.key"), None);
        assert!(!save_key("test-a.key", "   "));
        assert!(save_key("test-a.key", "  AIzaSy-one \n") && save_key("test-a.key", "AIzaSy-two"));
        assert_eq!(load_key("test-a.key").as_deref(), Some("AIzaSy-two"));
        assert!(!crate::paths::data("test-a.key.bak").exists());
        delete_key("test-a.key");
        assert_eq!(load_key("test-a.key"), None);
    }
}
