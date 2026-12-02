//! The encrypted database file.
//!
//! DN Invoicing keeps its SQLite database encrypted on disk. While the app is unlocked the
//! database lives in memory; every save serialises it, encrypts it and replaces the file
//! (written to a temporary file first, then renamed over the old one, so a crash can't leave a
//! half-written file).
//!
//! The data is encrypted with a random 256-bit data key (XChaCha20-Poly1305). The data key is
//! stored in the file's header several times, each copy "wrapped" (encrypted) with a key derived
//! from a secret by Argon2id:
//!   - one copy per login (username + password),
//!   - one copy for the recovery key, shown once when the login is created.
//! Changing the password only re-wraps the data key; the data itself is re-encrypted on the next
//! save with a fresh nonce, as on every save.
//!
//! File layout:
//!   b"DNINV1" | header length (u32, little-endian) | header (JSON) | nonce (24 bytes) | ciphertext
//! The header is authenticated as part of the data (associated data), so it can't be swapped.

use std::io::Write;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8; 6] = b"DNINV1";
const NONCE_LEN: usize = 24;

/// What can go wrong opening or saving the encrypted file.
#[derive(Debug)]
pub enum VaultError {
    /// The username or password (or recovery key) doesn't match.
    WrongLogin,
    /// The file isn't a DN Invoicing database, or it's damaged.
    Damaged(String),
    Io(std::io::Error),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::WrongLogin => write!(f, "The username or password is not correct"),
            VaultError::Damaged(why) => write!(f, "The database file can't be read ({why})"),
            VaultError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<std::io::Error> for VaultError {
    fn from(e: std::io::Error) -> Self {
        VaultError::Io(e)
    }
}

/// Argon2id cost settings, saved in the header so they can be raised later.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Kdf {
    /// Memory in KiB.
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Kdf {
    /// 64 MiB, 3 passes: a fraction of a second to unlock, slow to guess at.
    pub const DEFAULT: Kdf = Kdf { m_cost: 64 * 1024, t_cost: 3, p_cost: 1 };
    /// Cheap settings, only for tests.
    #[doc(hidden)]
    pub const FAST_FOR_TESTS: Kdf = Kdf { m_cost: 64, t_cost: 1, p_cost: 1 };

    fn derive(&self, secret: &[u8], salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let params = Params::new(self.m_cost, self.t_cost, self.p_cost, Some(32)).map_err(|e| VaultError::Damaged(e.to_string()))?;
        let mut out = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(secret, salt, out.as_mut())
            .map_err(|e| VaultError::Damaged(e.to_string()))?;
        Ok(out)
    }
}

/// One wrapped copy of the data key.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Slot {
    /// "password" or "recovery"
    kind: String,
    /// For password slots: the login name (compared ignoring case).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    salt: String,
    nonce: String,
    wrapped: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Header {
    version: u32,
    kdf: Kdf,
    slots: Vec<Slot>,
}

fn cipher(key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new_from_slice(key).expect("keys are 32 bytes")
}

fn xnonce(bytes: &[u8]) -> Result<XNonce, VaultError> {
    XNonce::try_from(bytes).map_err(|_| VaultError::Damaged("bad nonce".into()))
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system random number generator failed");
    b
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>, VaultError> {
    if s.len() % 2 != 0 {
        return Err(VaultError::Damaged("bad hex".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| VaultError::Damaged("bad hex".into())))
        .collect()
}

/// Recovery keys: 20 random bytes as 32 characters in groups of four, e.g.
/// `7KQ2-M9XD-...`. The alphabet leaves out I, L, O and U so it reads back easily.
const RECOVERY_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn new_recovery_key() -> Zeroizing<String> {
    let bytes = Zeroizing::new(random::<20>());
    let mut bits: u64 = 0;
    let mut n = 0;
    let mut out = Zeroizing::new(String::new());
    for b in bytes.iter() {
        bits = (bits << 8) | *b as u64;
        n += 8;
        while n >= 5 {
            n -= 5;
            out.push(RECOVERY_ALPHABET[((bits >> n) & 31) as usize] as char);
        }
    }
    let grouped: String = out.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-");
    Zeroizing::new(grouped)
}

/// A recovery key as typed: case, spaces and dashes don't matter, and O/I/L read as 0/1/1.
fn normalise_recovery_key(key: &str) -> Zeroizing<String> {
    Zeroizing::new(
        key.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                other => other,
            })
            .collect(),
    )
}

fn same_user(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// An unlocked encrypted database file: where it is, its header and the data key.
pub struct Vault {
    path: PathBuf,
    header: Header,
    data_key: Zeroizing<[u8; 32]>,
}

impl Vault {
    /// A new vault for `path` with one login and a recovery key (returned, to show once).
    /// Nothing is written until `save`.
    pub fn create(path: &Path, username: &str, password: &str, kdf: Kdf) -> Result<(Vault, Zeroizing<String>), VaultError> {
        let mut vault = Vault {
            path: path.to_path_buf(),
            header: Header { version: 1, kdf, slots: Vec::new() },
            data_key: Zeroizing::new(random::<32>()),
        };
        vault.set_login(username, password)?;
        let recovery = vault.replace_recovery_key()?;
        Ok((vault, recovery))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The login names in the file (readable without unlocking).
    pub fn usernames(path: &Path) -> Result<Vec<String>, VaultError> {
        let (header, _, _) = read(path)?;
        Ok(header.slots.into_iter().filter(|s| s.kind == "password").filter_map(|s| s.username).collect())
    }

    /// Opens the file with a login. Returns the vault and the decrypted database bytes.
    pub fn unlock(path: &Path, username: &str, password: &str) -> Result<(Vault, Zeroizing<Vec<u8>>), VaultError> {
        Self::open_with(path, |slot| slot.kind == "password" && slot.username.as_deref().is_some_and(|u| same_user(u, username)), password.as_bytes())
    }

    /// Opens the file with the recovery key (then set a new password with `set_login`).
    pub fn unlock_with_recovery_key(path: &Path, key: &str) -> Result<(Vault, Zeroizing<Vec<u8>>), VaultError> {
        let key = normalise_recovery_key(key);
        Self::open_with(path, |slot| slot.kind == "recovery", key.as_bytes())
    }

    fn open_with(path: &Path, pick: impl Fn(&Slot) -> bool, secret: &[u8]) -> Result<(Vault, Zeroizing<Vec<u8>>), VaultError> {
        let (header, header_bytes, body) = read(path)?;
        for slot in header.slots.iter().filter(|s| pick(s)) {
            let kek = header.kdf.derive(secret, &unhex(&slot.salt)?)?;
            let cipher = cipher(&kek);
            let nonce = unhex(&slot.nonce)?;
            if nonce.len() != NONCE_LEN {
                return Err(VaultError::Damaged("bad key nonce".into()));
            }
            let aad = slot_aad(slot);
            let Ok(mut key) = cipher.decrypt(&xnonce(&nonce)?, Payload { msg: &unhex(&slot.wrapped)?, aad: aad.as_bytes() }) else {
                continue;
            };
            if key.len() != 32 {
                key.zeroize();
                return Err(VaultError::Damaged("bad data key".into()));
            }
            let mut data_key = Zeroizing::new([0u8; 32]);
            data_key.copy_from_slice(&key);
            key.zeroize();
            let vault = Vault { path: path.to_path_buf(), header, data_key };
            let data = vault.decrypt_body(&header_bytes, &body)?;
            return Ok((vault, data));
        }
        Err(VaultError::WrongLogin)
    }

    fn decrypt_body(&self, header_bytes: &[u8], body: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        if body.len() < NONCE_LEN {
            return Err(VaultError::Damaged("too short".into()));
        }
        let (nonce, ciphertext) = body.split_at(NONCE_LEN);
        let cipher = cipher(&self.data_key);
        cipher
            .decrypt(&xnonce(nonce)?, Payload { msg: ciphertext, aad: header_bytes })
            .map(Zeroizing::new)
            .map_err(|_| VaultError::Damaged("the data doesn't match its key".into()))
    }

    fn wrap(&self, kind: &str, username: Option<&str>, secret: &[u8]) -> Result<Slot, VaultError> {
        let salt = random::<16>();
        let nonce = random::<NONCE_LEN>();
        let mut slot = Slot { kind: kind.into(), username: username.map(|u| u.trim().to_string()), salt: hex(&salt), nonce: hex(&nonce), wrapped: String::new() };
        let kek = self.header.kdf.derive(secret, &salt)?;
        let cipher = cipher(&kek);
        let aad = slot_aad(&slot);
        let wrapped = cipher
            .encrypt(&xnonce(&nonce)?, Payload { msg: self.data_key.as_ref(), aad: aad.as_bytes() })
            .map_err(|_| VaultError::Damaged("encryption failed".into()))?;
        slot.wrapped = hex(&wrapped);
        Ok(slot)
    }

    /// Sets the login: replaces every password slot with one for `username` / `password`.
    /// Takes effect in the file on the next `save`.
    pub fn set_login(&mut self, username: &str, password: &str) -> Result<(), VaultError> {
        let slot = self.wrap("password", Some(username), password.as_bytes())?;
        self.header.slots.retain(|s| s.kind != "password");
        self.header.slots.insert(0, slot);
        Ok(())
    }

    /// Makes a new recovery key (the old one stops working on the next `save`).
    pub fn replace_recovery_key(&mut self) -> Result<Zeroizing<String>, VaultError> {
        let key = new_recovery_key();
        let slot = self.wrap("recovery", None, normalise_recovery_key(&key).as_bytes())?;
        self.header.slots.retain(|s| s.kind != "recovery");
        self.header.slots.push(slot);
        Ok(key)
    }

    /// True if `password` is the current login's password (checked against its key slot only,
    /// so nothing is decrypted). Used before changing the login.
    pub fn check_password(&self, password: &str) -> bool {
        self.header.slots.iter().filter(|s| s.kind == "password").any(|slot| {
            let Ok(salt) = unhex(&slot.salt) else { return false };
            let Ok(kek) = self.header.kdf.derive(password.as_bytes(), &salt) else { return false };
            let (Ok(nonce), Ok(wrapped)) = (unhex(&slot.nonce), unhex(&slot.wrapped)) else { return false };
            let Ok(nonce) = xnonce(&nonce) else { return false };
            let aad = slot_aad(slot);
            cipher(&kek).decrypt(&nonce, Payload { msg: &wrapped, aad: aad.as_bytes() }).map(|mut k| k.zeroize()).is_ok()
        })
    }

    /// The current login name.
    pub fn username(&self) -> Option<&str> {
        self.header.slots.iter().find(|s| s.kind == "password").and_then(|s| s.username.as_deref())
    }

    /// Encrypts `data` (the serialised database) and replaces the file safely: a temporary file
    /// is written and flushed to disk first, then renamed over the old one.
    pub fn save(&self, data: &[u8]) -> Result<(), VaultError> {
        self.save_to(&self.path, data)
    }

    /// `save`, to another file (a backup), with the same logins and recovery key.
    pub fn save_to(&self, path: &Path, data: &[u8]) -> Result<(), VaultError> {
        let header_bytes = serde_json::to_vec(&self.header).map_err(|e| VaultError::Damaged(e.to_string()))?;
        let nonce = random::<NONCE_LEN>();
        let cipher = cipher(&self.data_key);
        let ciphertext = cipher
            .encrypt(&xnonce(&nonce)?, Payload { msg: data, aad: &header_bytes })
            .map_err(|_| VaultError::Damaged("encryption failed".into()))?;

        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(MAGIC)?;
            f.write_all(&(header_bytes.len() as u32).to_le_bytes())?;
            f.write_all(&header_bytes)?;
            f.write_all(&nonce)?;
            f.write_all(&ciphertext)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// The slot's identity, bound to its wrapped key so slots can't be moved between logins.
fn slot_aad(slot: &Slot) -> String {
    format!("{}:{}", slot.kind, slot.username.as_deref().unwrap_or("").to_lowercase())
}

/// Whether `path` is a DN Invoicing encrypted database.
pub fn is_vault(path: &Path) -> bool {
    std::fs::File::open(path)
        .and_then(|mut f| {
            let mut m = [0u8; 6];
            std::io::Read::read_exact(&mut f, &mut m)?;
            Ok(&m == MAGIC)
        })
        .unwrap_or(false)
}

/// The header (parsed and as stored) and the encrypted body.
fn read(path: &Path) -> Result<(Header, Vec<u8>, Vec<u8>), VaultError> {
    let bytes = std::fs::read(path)?;
    if bytes.len() < 10 || &bytes[..6] != MAGIC {
        return Err(VaultError::Damaged("not a DN Invoicing database".into()));
    }
    let len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
    let header_bytes = bytes.get(10..10 + len).ok_or_else(|| VaultError::Damaged("header cut short".into()))?.to_vec();
    let header: Header = serde_json::from_slice(&header_bytes).map_err(|e| VaultError::Damaged(e.to_string()))?;
    if header.version != 1 {
        return Err(VaultError::Damaged(format!("made by a newer DN Invoicing (format {})", header.version)));
    }
    Ok((header, header_bytes, bytes[10 + len..].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_keys_read_back_forgivingly() {
        let key = new_recovery_key();
        assert_eq!(key.len(), 39); // 32 characters + 7 dashes
        assert!(key.chars().all(|c| c == '-' || RECOVERY_ALPHABET.contains(&(c as u8))));
        let typed = key.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l");
        assert_eq!(normalise_recovery_key(&typed), normalise_recovery_key(&key));
    }
}
