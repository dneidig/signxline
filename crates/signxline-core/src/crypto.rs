//! Envelope encryption: a master key wraps per-account keys, and account keys
//! seal data with AES-256-GCM.
//!
//! No `Debug`, `Display` or error text in this module contains key bytes.

use std::fmt;

use aes_gcm::aead::{Aead, Nonce, Payload};
use aes_gcm::{Aes256Gcm, Key, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rand::TryRng;
use rand::rngs::SysRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Length of an AES-GCM nonce in bytes.
const NONCE_LEN: usize = 12;
/// Length of an AES-GCM tag in bytes.
const TAG_LEN: usize = 16;

/// A secret string (a password, a token). Its `Debug` output is redacted;
/// it has no `Display` and no `==` (a derived one would not be constant-time).
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl Secret {
    /// The secret text.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// Errors of the crypto functions. None of them carries key bytes.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CryptoError {
    /// The input has the wrong length or encoding.
    #[error("malformed key or ciphertext")]
    Malformed,
    /// Authentication failed: wrong key, wrong associated data or tampered data.
    #[error("authentication failed")]
    AuthFailed,
    /// The data was wrapped under another key than the one offered.
    #[error("data was wrapped under key id {expected}, but key id {found} was offered")]
    WrongKey {
        /// The id of the key that wrapped the data.
        expected: String,
        /// The id of the key that was offered.
        found: String,
    },
}

/// Fills an array with bytes from the operating system's random number
/// generator.
///
/// # Panics
/// If the operating system's random number generator fails.
fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    SysRng
        .try_fill_bytes(&mut out)
        .expect("operating system random number generator failed");
    out
}

/// A fresh random 32-byte key, for example a data key for [`seal`].
///
/// # Panics
/// If the operating system's random number generator fails.
#[must_use]
pub fn generate_key() -> [u8; 32] {
    random_bytes()
}

/// Lower-case hex of `bytes`.
fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(char::from(HEX[usize::from(b >> 4)]));
        s.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    s
}

fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key))
}

/// The 32-byte master key. It has no `Clone`, no serde and no `Display`;
/// its `Debug` shows only its id.
pub struct MasterKey {
    key: [u8; 32],
}

impl MasterKey {
    /// Decodes a master key from standard base64 (with padding).
    ///
    /// # Errors
    /// [`CryptoError::Malformed`] if `s` is not valid base64 or does not
    /// decode to exactly 32 bytes.
    pub fn from_base64(s: &str) -> Result<MasterKey, CryptoError> {
        let bytes = STANDARD.decode(s).map_err(|_| CryptoError::Malformed)?;
        let key: [u8; 32] = bytes.try_into().map_err(|_| CryptoError::Malformed)?;
        Ok(MasterKey { key })
    }

    /// A fresh random master key.
    ///
    /// # Panics
    /// If the operating system's random number generator fails.
    #[must_use]
    pub fn generate() -> MasterKey {
        MasterKey {
            key: random_bytes(),
        }
    }

    /// The key as standard base64 (with padding).
    #[must_use]
    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.key)
    }

    /// The first 16 lower-case hex characters of SHA-256 of the key.
    #[must_use]
    pub fn id(&self) -> String {
        let digest = Sha256::digest(self.key);
        to_hex(&digest[..8])
    }

    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.key
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MasterKey({})", self.id())
    }
}

/// A 32-byte key encrypted under a key-encryption key (KEK).
///
/// Serialised with `kek_id` as a string and `nonce` and `ciphertext` as
/// standard base64 strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedKey {
    /// The id of the KEK that wrapped the key.
    pub kek_id: String,
    /// The AES-GCM nonce.
    #[serde(with = "b64_nonce")]
    pub nonce: [u8; 12],
    /// The encrypted key followed by the 16-byte tag.
    #[serde(with = "b64_vec")]
    pub ciphertext: Vec<u8>,
}

mod b64_vec {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

mod b64_nonce {
    use serde::{Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(v: &[u8; 12], s: S) -> Result<S::Ok, S::Error> {
        super::b64_vec::serialize(v, s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 12], D::Error> {
        let bytes = super::b64_vec::deserialize(d)?;
        bytes
            .try_into()
            .map_err(|_| serde::de::Error::custom("nonce must be exactly 12 bytes"))
    }
}

/// Wraps `key` under `kek` with AES-256-GCM, a fresh random nonce and
/// `kek_id` as associated data.
///
/// # Panics
/// If the operating system's random number generator fails, or if AES-GCM
/// encryption fails (impossible for a 32-byte key).
#[must_use]
pub fn wrap_key(kek: &[u8; 32], kek_id: &str, key: &[u8; 32]) -> WrappedKey {
    let nonce: [u8; NONCE_LEN] = random_bytes();
    let ciphertext = cipher(kek)
        .encrypt(
            &Nonce::<Aes256Gcm>::from(nonce),
            Payload {
                msg: key,
                aad: kek_id.as_bytes(),
            },
        )
        .expect("AES-GCM encryption of a 32-byte key failed");
    WrappedKey {
        kek_id: kek_id.to_string(),
        nonce,
        ciphertext,
    }
}

/// Unwraps a key wrapped by [`wrap_key`].
///
/// # Errors
/// [`CryptoError::WrongKey`] if `w` was wrapped under another key id (checked
/// before any decryption); [`CryptoError::AuthFailed`] if decryption fails;
/// [`CryptoError::Malformed`] if the plaintext is not 32 bytes.
pub fn unwrap_key(kek: &[u8; 32], kek_id: &str, w: &WrappedKey) -> Result<[u8; 32], CryptoError> {
    if w.kek_id != kek_id {
        return Err(CryptoError::WrongKey {
            expected: w.kek_id.clone(),
            found: kek_id.to_string(),
        });
    }
    let plain = cipher(kek)
        .decrypt(
            &Nonce::<Aes256Gcm>::from(w.nonce),
            Payload {
                msg: &w.ciphertext,
                aad: kek_id.as_bytes(),
            },
        )
        .map_err(|_| CryptoError::AuthFailed)?;
    plain.try_into().map_err(|_| CryptoError::Malformed)
}

/// Encrypts `plaintext` with AES-256-GCM and a fresh random nonce. The output
/// is `nonce(12) ‖ ciphertext ‖ tag(16)`.
///
/// # Panics
/// If the operating system's random number generator fails, or if AES-GCM
/// encryption fails (only for inputs far beyond any practical size).
#[must_use]
pub fn seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let nonce: [u8; NONCE_LEN] = random_bytes();
    let ciphertext = cipher(key)
        .encrypt(
            &Nonce::<Aes256Gcm>::from(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("AES-GCM encryption failed");
    let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    out
}

/// Decrypts the output of [`seal`].
///
/// # Errors
/// [`CryptoError::Malformed`] if `sealed` is shorter than a nonce and a tag;
/// [`CryptoError::AuthFailed`] if decryption fails.
pub fn open(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        return Err(CryptoError::Malformed);
    }
    let (nonce, ciphertext) = sealed
        .split_first_chunk::<NONCE_LEN>()
        .ok_or(CryptoError::Malformed)?;
    cipher(key)
        .decrypt(
            &Nonce::<Aes256Gcm>::from(*nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CryptoError::AuthFailed)
}

/// Holds the master key and wraps and unwraps account keys under it.
#[derive(Debug)]
pub struct KeyRing {
    master: MasterKey,
}

impl KeyRing {
    /// A key ring over `master`.
    #[must_use]
    pub fn new(master: MasterKey) -> KeyRing {
        KeyRing { master }
    }

    /// A fresh random account key and the same key wrapped under the master
    /// key (with `kek_id` = the master key's id).
    ///
    /// # Panics
    /// If the operating system's random number generator fails.
    #[must_use]
    pub fn new_account_key(&self) -> ([u8; 32], WrappedKey) {
        let key: [u8; 32] = random_bytes();
        let wrapped = wrap_key(self.master.bytes(), &self.master.id(), &key);
        (key, wrapped)
    }

    /// Unwraps an account key wrapped under the master key.
    ///
    /// # Errors
    /// As [`unwrap_key`].
    pub fn account_key(&self, w: &WrappedKey) -> Result<[u8; 32], CryptoError> {
        unwrap_key(self.master.bytes(), &self.master.id(), w)
    }

    /// The master key's id.
    #[must_use]
    pub fn master_id(&self) -> String {
        self.master.id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_key_gives_fresh_keys() {
        assert_ne!(generate_key(), generate_key());
    }
}
