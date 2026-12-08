//! "Remember on this PC": the derived vault key, sealed with DPAPI for the
//! current user, so the app opens without the master password.
//!
//! Anyone signed in to this Windows account can open the vault; other users,
//! machines or a copied disk can't.

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::platform::dpapi;

const ENTROPY: &[u8] = b"riot-account-manager/remember/v1";
const KEY_LEN: usize = 32;

fn file() -> PathBuf {
    crate::paths::data_dir().join("remember.bin")
}

pub fn is_enabled() -> bool {
    file().is_file()
}

pub fn save(key: &[u8; KEY_LEN]) -> std::io::Result<()> {
    save_to(&file(), key)
}

pub fn load() -> Option<Zeroizing<[u8; KEY_LEN]>> {
    load_from(&file())
}

pub fn forget() {
    let _ = std::fs::remove_file(file());
}

fn save_to(path: &Path, key: &[u8; KEY_LEN]) -> std::io::Result<()> {
    let sealed = dpapi::protect(key, ENTROPY).map_err(std::io::Error::other)?;
    crate::paths::write_atomic(path, &sealed)
}

fn load_from(path: &Path) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    let sealed = std::fs::read(path).ok()?;
    let plain = Zeroizing::new(dpapi::unprotect(&sealed, ENTROPY).ok()?);
    let key: [u8; KEY_LEN] = plain.as_slice().try_into().ok()?;
    Some(Zeroizing::new(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_key_roundtrips_and_is_not_stored_in_clear() {
        let dir = std::env::temp_dir().join(format!("riot-acc-remember-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("remember.bin");
        let key = [7u8; KEY_LEN];

        save_to(&path, &key).unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert!(
            !raw.windows(KEY_LEN).any(|w| w == key),
            "key written in clear"
        );
        assert_eq!(*load_from(&path).unwrap(), key);

        std::fs::write(&path, b"garbage").unwrap();
        assert!(load_from(&path).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
