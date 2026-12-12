//! Account export/import. Unlike the vault, an export is not tied to this
//! Windows account (no DPAPI), so it is protected by its own password:
//! Argon2id + XChaCha20-Poly1305, header fields bound as associated data.

use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::vault::{self, Account, KdfCost};

const FORMAT: &str = "riot-account-manager-export";
const VERSION: u32 = 1;
pub const EXTENSION: &str = "ramx";

#[derive(Debug)]
pub enum BackupError {
    WrongPassword,
    /// Not an export from this app, or a newer format.
    NotABackup,
    Io(std::io::Error),
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
    version: u32,
    kdf: KdfCost,
    salt: String,
    nonce: String,
}

impl Header {
    fn aad(&self) -> Vec<u8> {
        format!(
            "{}|{}|{}|{}|{}|{}",
            self.format, self.version, self.kdf.m_kib, self.kdf.t, self.kdf.p, self.salt
        )
        .into_bytes()
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    #[serde(flatten)]
    header: Header,
    data: String,
}

pub fn export(path: &Path, accounts: &[Account], password: &str) -> Result<(), BackupError> {
    export_with(path, accounts, password, KdfCost::default())
}

fn export_with(
    path: &Path,
    accounts: &[Account],
    password: &str,
    kdf: KdfCost,
) -> Result<(), BackupError> {
    let salt = vault::random::<16>();
    let nonce = vault::random::<24>();
    let header = Header {
        format: FORMAT.into(),
        version: VERSION,
        kdf,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
    };
    let plain = Zeroizing::new(serde_json::to_vec(accounts).expect("accounts serialize"));
    let key = vault::derive_key(password, &salt, kdf).map_err(|_| BackupError::NotABackup)?;
    let sealed = XChaCha20Poly1305::new_from_slice(key.as_ref())
        .expect("32-byte key")
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &plain,
                aad: &header.aad(),
            },
        )
        .expect("encryption of an in-memory buffer");
    let file = File {
        header,
        data: B64.encode(sealed),
    };
    let json = serde_json::to_vec_pretty(&file).expect("export serializes");
    crate::paths::write_atomic(path, &json).map_err(BackupError::Io)
}

pub fn import(path: &Path, password: &str) -> Result<Vec<Account>, BackupError> {
    let raw = std::fs::read(path).map_err(BackupError::Io)?;
    let file: File = serde_json::from_slice(&raw).map_err(|_| BackupError::NotABackup)?;
    let header = &file.header;
    if header.format != FORMAT || header.version != VERSION {
        return Err(BackupError::NotABackup);
    }
    let decode = |s: &str| B64.decode(s).map_err(|_| BackupError::NotABackup);
    let salt = decode(&header.salt)?;
    let nonce: [u8; 24] = decode(&header.nonce)?
        .try_into()
        .map_err(|_| BackupError::NotABackup)?;
    let sealed = decode(&file.data)?;
    let key =
        vault::derive_key(password, &salt, header.kdf).map_err(|_| BackupError::NotABackup)?;
    let plain = Zeroizing::new(
        XChaCha20Poly1305::new_from_slice(key.as_ref())
            .expect("32-byte key")
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &sealed,
                    aad: &header.aad(),
                },
            )
            .map_err(|_| BackupError::WrongPassword)?,
    );
    let mut accounts: Vec<Account> =
        serde_json::from_slice(&plain).map_err(|_| BackupError::NotABackup)?;
    // Ids and sign-in history belong to the vault the accounts came from.
    for a in &mut accounts {
        a.id = 0;
        a.last_used = 0;
    }
    Ok(accounts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEAP: KdfCost = KdfCost {
        m_kib: 64,
        t: 1,
        p: 1,
    };

    fn account(user: &str) -> Account {
        Account {
            id: 7,
            label: "Main".into(),
            username: user.into(),
            password: "hunter2!".into(),
            game: "valorant".into(),
            last_used: 123,
            avatar: Some(4),
            puuid: None,
        }
    }

    #[test]
    fn export_round_trips_and_rejects_wrong_password() {
        let dir = std::env::temp_dir().join(format!("ram-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("accounts.ramx");
        export_with(
            &path,
            &[account("alice"), account("bob")],
            "export pass",
            CHEAP,
        )
        .unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("alice") && !text.contains("hunter2!"));

        let back = import(&path, "export pass").unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[1].username, "bob");
        assert_eq!(back[1].password, "hunter2!");
        assert_eq!(
            (back[1].id, back[1].last_used, back[1].avatar),
            (0, 0, Some(4))
        );

        assert!(matches!(
            import(&path, "wrong"),
            Err(BackupError::WrongPassword)
        ));

        std::fs::write(&path, b"{\"accounts\":[]}").unwrap();
        assert!(matches!(
            import(&path, "export pass"),
            Err(BackupError::NotABackup)
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
