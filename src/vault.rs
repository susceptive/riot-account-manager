//! Encrypted account vault.
//!
//! Layers, inside out:
//! 1. Accounts serialized to JSON.
//! 2. Sealed with XChaCha20-Poly1305 under a key derived from the master
//!    password with Argon2id (params stored per vault). All header fields are
//!    associated data, so tampering with KDF params or format markers fails
//!    decryption.
//! 3. Wrapped with DPAPI (current user), so a copied vault file is useless on
//!    another machine or Windows account even if the master password leaks.
//!
//! The derived key is kept only while unlocked and is zeroized on drop, as are
//! decrypted passwords.

use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::platform::dpapi;

const FORMAT: &str = "riot-account-manager-vault";
const VERSION: u32 = 1;
const CIPHER: &str = "xchacha20poly1305";
const KDF_ALG: &str = "argon2id-v19";
const OS_BINDING: &str = "dpapi-user";
const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

pub const MIN_MASTER_LEN: usize = 8;

/// Defaults use 4x the memory of RFC 9106's second recommended option
/// (64 MiB, t=3, p=4).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfCost {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl Default for KdfCost {
    fn default() -> Self {
        Self {
            m_kib: 256 * 1024,
            t: 3,
            p: 4,
        }
    }
}

#[derive(Debug)]
pub enum VaultError {
    WrongPassword,
    Corrupt,
    /// DPAPI refused: the file belongs to another Windows user or machine.
    OsBinding,
    Unsupported,
    Io(std::io::Error),
}

impl From<std::io::Error> for VaultError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: u64,
    pub label: String,
    pub username: String,
    pub password: String,
    /// Game id from [`crate::games::GAMES`]; unknown ids fall back to the first game.
    pub game: String,
    /// Unix seconds of the last sign-in, 0 if never.
    #[serde(default)]
    pub last_used: u64,
    /// Profile picture index (see `ui::avatars`); `None` for accounts saved
    /// before avatars existed, which get a random one on unlock.
    #[serde(default)]
    pub avatar: Option<u16>,
    /// Riot's id for the account (PUUID), learned when it signs in through
    /// this app; tells which account Riot Client is signed in with.
    #[serde(default)]
    pub puuid: Option<String>,
}

impl Drop for Account {
    fn drop(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct VaultData {
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub next_id: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct KdfHeader {
    alg: String,
    #[serde(flatten)]
    cost: KdfCost,
    salt: String,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    format: String,
    version: u32,
    kdf: KdfHeader,
    cipher: String,
    os_binding: String,
    nonce: String,
    data: String,
}

impl Envelope {
    /// Associated data: every header field that influences decryption.
    fn aad(&self) -> Vec<u8> {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.format,
            self.version,
            self.kdf.alg,
            self.kdf.cost.m_kib,
            self.kdf.cost.t,
            self.kdf.cost.p,
            self.kdf.salt,
            self.cipher,
            self.os_binding
        )
        .into_bytes()
    }
}

pub struct Vault {
    path: PathBuf,
    key: Zeroizing<[u8; KEY_LEN]>,
    kdf: KdfHeader,
    salt: [u8; SALT_LEN],
    pub data: VaultData,
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("OS random number generator unavailable");
    b
}

pub(crate) fn derive_key(
    master: &str,
    salt: &[u8],
    cost: KdfCost,
) -> Result<Zeroizing<[u8; KEY_LEN]>, VaultError> {
    let params = Params::new(cost.m_kib, cost.t, cost.p, Some(KEY_LEN))
        .map_err(|_| VaultError::Unsupported)?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(master.as_bytes(), salt, key.as_mut())
        .map_err(|_| VaultError::Unsupported)?;
    Ok(key)
}

impl Vault {
    pub fn exists(path: &Path) -> bool {
        path.is_file()
    }

    /// Also writes the file.
    pub fn create(path: &Path, master: &str, cost: KdfCost) -> Result<Self, VaultError> {
        let salt = random::<SALT_LEN>();
        let key = derive_key(master, &salt, cost)?;
        let vault = Self {
            path: path.to_owned(),
            key,
            kdf: KdfHeader {
                alg: KDF_ALG.into(),
                cost,
                salt: B64.encode(salt),
            },
            salt,
            data: VaultData::default(),
        };
        vault.save()?;
        Ok(vault)
    }

    pub fn open(path: &Path, master: &str) -> Result<Self, VaultError> {
        Self::open_with(path, |salt, cost| derive_key(master, salt, cost))
    }

    /// Opens with a key saved earlier by [`Vault::key`] ("remember on this PC").
    pub fn open_with_key(path: &Path, key: &[u8; KEY_LEN]) -> Result<Self, VaultError> {
        Self::open_with(path, |_, _| Ok(Zeroizing::new(*key)))
    }

    /// For storing under DPAPI.
    pub fn key(&self) -> &[u8; KEY_LEN] {
        &self.key
    }

    fn open_with(
        path: &Path,
        key_for: impl FnOnce(&[u8], KdfCost) -> Result<Zeroizing<[u8; KEY_LEN]>, VaultError>,
    ) -> Result<Self, VaultError> {
        let raw = std::fs::read(path)?;
        let env: Envelope = serde_json::from_slice(&raw).map_err(|_| VaultError::Corrupt)?;
        if env.format != FORMAT
            || env.cipher != CIPHER
            || env.kdf.alg != KDF_ALG
            || env.os_binding != OS_BINDING
        {
            return Err(VaultError::Unsupported);
        }
        if env.version != VERSION {
            return Err(VaultError::Unsupported);
        }
        let salt: [u8; SALT_LEN] = B64
            .decode(&env.kdf.salt)
            .ok()
            .and_then(|s| s.try_into().ok())
            .ok_or(VaultError::Corrupt)?;
        let nonce: [u8; NONCE_LEN] = B64
            .decode(&env.nonce)
            .ok()
            .and_then(|n| n.try_into().ok())
            .ok_or(VaultError::Corrupt)?;
        let wrapped = B64.decode(&env.data).map_err(|_| VaultError::Corrupt)?;
        let sealed = dpapi::unprotect(&wrapped, &salt).map_err(|_| VaultError::OsBinding)?;

        let key = key_for(&salt, env.kdf.cost)?;
        let cipher =
            XChaCha20Poly1305::new_from_slice(key.as_ref()).map_err(|_| VaultError::Corrupt)?;
        let aad = env.aad();
        let plain = Zeroizing::new(
            cipher
                .decrypt(
                    &XNonce::from(nonce),
                    Payload {
                        msg: &sealed,
                        aad: &aad,
                    },
                )
                .map_err(|_| VaultError::WrongPassword)?,
        );
        let data: VaultData = serde_json::from_slice(&plain).map_err(|_| VaultError::Corrupt)?;
        Ok(Self {
            path: path.to_owned(),
            key,
            kdf: env.kdf,
            salt,
            data,
        })
    }

    /// Re-encrypts with a fresh nonce and atomically replaces the file.
    pub fn save(&self) -> Result<(), VaultError> {
        let nonce = random::<NONCE_LEN>();
        let mut env = Envelope {
            format: FORMAT.into(),
            version: VERSION,
            kdf: self.kdf.clone(),
            cipher: CIPHER.into(),
            os_binding: OS_BINDING.into(),
            nonce: B64.encode(nonce),
            data: String::new(),
        };
        let plain =
            Zeroizing::new(serde_json::to_vec(&self.data).map_err(|_| VaultError::Corrupt)?);
        let cipher = XChaCha20Poly1305::new_from_slice(self.key.as_ref())
            .map_err(|_| VaultError::Corrupt)?;
        let aad = env.aad();
        let sealed = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &plain,
                    aad: &aad,
                },
            )
            .map_err(|_| VaultError::Corrupt)?;
        let wrapped = dpapi::protect(&sealed, &self.salt).map_err(|_| VaultError::OsBinding)?;
        env.data = B64.encode(wrapped);

        let json = serde_json::to_vec_pretty(&env).map_err(|_| VaultError::Corrupt)?;
        crate::paths::write_atomic(&self.path, &json)?;
        Ok(())
    }

    pub fn add(&mut self, mut account: Account) {
        self.data.next_id += 1;
        account.id = self.data.next_id;
        self.data.accounts.push(account);
    }

    /// Adds the accounts not already present (same username and game);
    /// returns how many were added.
    pub fn merge(&mut self, accounts: Vec<Account>) -> usize {
        let mut added = 0;
        for account in accounts {
            let exists = self.data.accounts.iter().any(|a| {
                a.game == account.game && a.username.eq_ignore_ascii_case(&account.username)
            });
            if !exists {
                self.add(account);
                added += 1;
            }
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEAP: KdfCost = KdfCost {
        m_kib: 64,
        t: 1,
        p: 1,
    };

    fn temp_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("riot-acc-vault-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("vault.json")
    }

    fn account(user: &str, pass: &str) -> Account {
        Account {
            id: 0,
            label: "Main".into(),
            username: user.into(),
            password: pass.into(),
            game: "valorant".into(),
            last_used: 0,
            avatar: Some(3),
            puuid: None,
        }
    }

    #[test]
    fn remembered_key_reopens_and_stale_key_is_rejected() {
        let path = temp_path("remember");
        let mut v = Vault::create(&path, "correct horse", CHEAP).unwrap();
        v.add(account("player2", "secret"));
        v.save().unwrap();
        let key = *v.key();

        let reopened = Vault::open_with_key(&path, &key).unwrap();
        assert_eq!(reopened.data.accounts[0].username, "player2");

        // "Forgot password" creates a new vault with a new salt; the old key must not open it.
        Vault::create(&path, "another horse", CHEAP).unwrap();
        assert!(matches!(
            Vault::open_with_key(&path, &key),
            Err(VaultError::WrongPassword)
        ));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn roundtrip_and_wrong_password() {
        let path = temp_path("roundtrip");
        let mut v = Vault::create(&path, "correct horse", CHEAP).unwrap();
        v.add(account("player1", "pässwörd-ğüş"));
        v.save().unwrap();

        let file = std::fs::read_to_string(&path).unwrap();
        assert!(
            !file.contains("player1") && !file.contains("pässwörd"),
            "plaintext leaked to disk"
        );

        let opened = Vault::open(&path, "correct horse").unwrap();
        assert_eq!(opened.data.accounts.len(), 1);
        assert_eq!(opened.data.accounts[0].username, "player1");
        assert_eq!(opened.data.accounts[0].password, "pässwörd-ğüş");
        assert_eq!(opened.data.accounts[0].id, 1);

        assert!(matches!(
            Vault::open(&path, "wrong horse"),
            Err(VaultError::WrongPassword)
        ));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn tampered_kdf_params_are_rejected() {
        let path = temp_path("tamper");
        Vault::create(&path, "correct horse", CHEAP).unwrap();
        let mut env: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        env["kdf"]["t"] = 2.into();
        std::fs::write(&path, serde_json::to_vec(&env).unwrap()).unwrap();
        assert!(matches!(
            Vault::open(&path, "correct horse"),
            Err(VaultError::WrongPassword)
        ));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }
}
