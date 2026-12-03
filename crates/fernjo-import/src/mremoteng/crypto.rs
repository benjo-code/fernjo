//! mRemoteNG AES-GCM secret decryption and encryption.
//!
//! Layout: `base64(salt[16] || nonce[16] || ciphertext || tag[16])`. AES-256-GCM with a 16-byte nonce,
//! the salt as associated data; key = PBKDF2-HMAC-SHA1 (32 bytes) over the password with one byte
//! per character (U+0000 to U+00FF). The encrypted text itself is UTF-8.

use aes_gcm::AesGcm;
use aes_gcm::aead::consts::U16;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::aes::Aes256;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use secrecy::{ExposeSecret, SecretString};
use sha1::Sha1;
use zeroize::Zeroizing;

pub const DEFAULT_KEY: &str = "mR3m";
/// The plaintext of the root's `Protected` attribute in a file under the default key.
pub const NOT_PROTECTED_MARKER: &str = "ThisIsNotProtected";
/// The plaintext of the root's `Protected` attribute in a file with a password of the user's own.
pub const PROTECTED_MARKER: &str = "ThisIsProtected";
pub const MIN_ITERATIONS: u32 = 1000;
pub const MAX_ITERATIONS: u32 = 1_000_000;

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 16;
const TAG_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    #[error("not valid base64")]
    BadBase64,
    #[error("too short to be an encrypted secret")]
    TooShort,
    #[error("authentication failed")]
    Authentication,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EncryptError {
    #[error("iteration count out of range")]
    Iterations,
    #[error("a character of the password is above U+00FF")]
    PasswordCharacter,
    #[error("no random source")]
    Random,
    #[error("encryption failed")]
    Cipher,
}

/// The password as mRemoteNG turns it into bytes: one byte per character, so U+00E4 is the byte
/// `0xE4` and not its two UTF-8 bytes. `None` for a password with a character above U+00FF,
/// which mRemoteNG cannot use.
fn password_bytes(password: &SecretString) -> Option<Zeroizing<Vec<u8>>> {
    let typed = password.expose_secret();
    // never longer than the UTF-8 form, so the buffer is not moved and leaves no copy behind
    let mut bytes = Zeroizing::new(Vec::with_capacity(typed.len()));
    for c in typed.chars() {
        bytes.push(u8::try_from(c).ok()?);
    }
    Some(bytes)
}

/// Whether mRemoteNG can use `password` as the password of a file.
pub fn usable_password(password: &SecretString) -> bool {
    password
        .expose_secret()
        .chars()
        .all(|c| u8::try_from(c).is_ok())
}

/// PBKDF2-HMAC-SHA1 over `password_bytes`: the AES-256 key of one value.
fn derive_key(key: &SecretString, salt: &[u8], iterations: u32) -> Option<Zeroizing<[u8; 32]>> {
    let password = password_bytes(key)?;
    let mut derived = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<Sha1>(&password, salt, iterations, derived.as_mut());
    Some(derived)
}

/// Encrypts one value the mRemoteNG way, with a fresh random salt and nonce. Iteration counts
/// that `decrypt` refuses are refused here too, so every value written can be read again.
pub fn encrypt(
    plaintext: &str,
    key: &SecretString,
    iterations: u32,
) -> Result<String, EncryptError> {
    if !(MIN_ITERATIONS..=MAX_ITERATIONS).contains(&iterations) {
        return Err(EncryptError::Iterations);
    }
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt).map_err(|_| EncryptError::Random)?;
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| EncryptError::Random)?;

    let derived = derive_key(key, &salt, iterations).ok_or(EncryptError::PasswordCharacter)?;
    let cipher = AesGcm::<Aes256, U16>::new_from_slice(derived.as_ref())
        .map_err(|_| EncryptError::Cipher)?;
    let sealed = cipher
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: plaintext.as_bytes(),
                aad: &salt,
            },
        )
        .map_err(|_| EncryptError::Cipher)?;

    let mut raw = Vec::with_capacity(SALT_LEN + NONCE_LEN + sealed.len());
    raw.extend_from_slice(&salt);
    raw.extend_from_slice(&nonce);
    raw.extend_from_slice(&sealed);
    Ok(STANDARD.encode(raw))
}

/// Decrypts one mRemoteNG secret. Iteration counts outside `MIN_ITERATIONS..=MAX_ITERATIONS` are
/// refused as `Authentication` before any key derivation, so a hostile file cannot make the
/// importer spin.
pub fn decrypt(
    secret_b64: &str,
    key: &SecretString,
    iterations: u32,
) -> Result<Zeroizing<String>, CryptoError> {
    let raw = Zeroizing::new(
        STANDARD
            .decode(secret_b64.trim())
            .map_err(|_| CryptoError::BadBase64)?,
    );
    if raw.len() < SALT_LEN + NONCE_LEN + TAG_LEN {
        return Err(CryptoError::TooShort);
    }
    if !(MIN_ITERATIONS..=MAX_ITERATIONS).contains(&iterations) {
        return Err(CryptoError::Authentication);
    }
    let (salt, rest) = raw.split_at(SALT_LEN);
    let (nonce, ciphertext) = rest.split_at(NONCE_LEN);

    let derived = derive_key(key, salt, iterations).ok_or(CryptoError::Authentication)?;
    let cipher = AesGcm::<Aes256, U16>::new_from_slice(derived.as_ref())
        .map_err(|_| CryptoError::Authentication)?;
    let plain = cipher
        .decrypt(
            nonce.try_into().map_err(|_| CryptoError::Authentication)?,
            Payload {
                msg: ciphertext,
                aad: salt,
            },
        )
        .map_err(|_| CryptoError::Authentication)?;
    let plain = Zeroizing::new(plain);
    String::from_utf8(plain.to_vec())
        .map(Zeroizing::new)
        .map_err(|_| CryptoError::Authentication)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use secrecy::SecretString;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Vector {
        password: String,
        iterations: u32,
        plaintext: String,
        secret: String,
    }

    fn vectors() -> Vec<Vector> {
        let raw = include_str!("../../tests/fixtures/vectors.json");
        serde_json::from_str(raw).unwrap()
    }

    fn key(s: &str) -> SecretString {
        SecretString::from(s.to_owned())
    }

    #[test]
    fn decrypts_every_independent_vector() {
        let vs = vectors();
        assert!(vs.len() >= 4);
        for v in vs {
            let out = decrypt(&v.secret, &key(&v.password), v.iterations).unwrap();
            assert_eq!(*out, v.plaintext);
        }
    }

    #[test]
    fn first_vector_uses_the_default_key() {
        assert_eq!(vectors()[0].password, DEFAULT_KEY);
    }

    #[test]
    fn wrong_key_is_authentication_error() {
        let v = &vectors()[0];
        assert_eq!(
            decrypt(&v.secret, &key("nope"), v.iterations).unwrap_err(),
            CryptoError::Authentication
        );
    }

    #[test]
    fn flipped_ciphertext_byte_is_authentication_error() {
        let v = &vectors()[0];
        let mut raw = STANDARD.decode(&v.secret).unwrap();
        raw[33] ^= 1;
        let tampered = STANDARD.encode(raw);
        assert_eq!(
            decrypt(&tampered, &key(&v.password), v.iterations).unwrap_err(),
            CryptoError::Authentication
        );
    }

    #[test]
    fn too_short_input_is_too_short() {
        let short = STANDARD.encode([0u8; 47]);
        assert_eq!(
            decrypt(&short, &key("mR3m"), 1000).unwrap_err(),
            CryptoError::TooShort
        );
    }

    #[test]
    fn bad_base64_is_bad_base64() {
        assert_eq!(
            decrypt("not base64 !!!", &key("mR3m"), 1000).unwrap_err(),
            CryptoError::BadBase64
        );
    }

    /// Values the real mRemoteNG 1.76.20 encrypted under made-up passwords, among them every
    /// character from U+00A0 to U+00FF.
    #[test]
    fn decrypts_values_written_by_mremoteng() {
        let raw = include_str!("../../tests/fixtures/mremoteng-1.76.20-vectors.json");
        let vs: Vec<Vector> = serde_json::from_str(raw).unwrap();
        assert!(vs.len() >= 4);
        for (i, v) in vs.into_iter().enumerate() {
            let out = decrypt(&v.secret, &key(&v.password), v.iterations)
                .unwrap_or_else(|e| panic!("value {i}: {e}"));
            assert_eq!(*out, v.plaintext);
        }
    }

    #[test]
    fn a_password_character_above_u00ff_is_refused_and_never_cut_to_a_byte() {
        // `€` is U+20AC; cut to one byte it would be `¬` (U+00AC)
        let (euro, cut) = (key("price-€-0123456"), key("price-¬-0123456"));
        assert_eq!(
            encrypt("x", &euro, 1000).unwrap_err(),
            EncryptError::PasswordCharacter
        );
        let c = encrypt("x", &cut, 1000).unwrap();
        assert_eq!(
            decrypt(&c, &euro, 1000).unwrap_err(),
            CryptoError::Authentication
        );
    }

    #[test]
    fn encrypt_round_trips_through_decrypt() {
        let k = key("pässwörd-§ÿ-0123");
        let c = encrypt("Grüße 🔐", &k, 10_000).unwrap();
        assert_eq!(*decrypt(&c, &k, 10_000).unwrap(), "Grüße 🔐");
    }

    #[test]
    fn every_value_gets_its_own_salt_and_nonce() {
        let k = key("mR3m");
        let (a, b) = (
            encrypt("x", &k, 1000).unwrap(),
            encrypt("x", &k, 1000).unwrap(),
        );
        let (a, b) = (STANDARD.decode(a).unwrap(), STANDARD.decode(b).unwrap());
        assert_ne!(a[..16], b[..16]);
        assert_ne!(a[16..32], b[16..32]);
    }

    #[test]
    fn encrypt_refuses_iterations_the_reader_refuses() {
        for it in [999, 1_000_001] {
            assert_eq!(
                encrypt("x", &key("mR3m"), it).unwrap_err(),
                EncryptError::Iterations
            );
        }
    }

    #[test]
    fn iterations_below_1000_or_above_1_000_000_are_refused_before_deriving() {
        let v = &vectors()[0];
        for it in [0, 999, 1_000_001, u32::MAX] {
            let started = std::time::Instant::now();
            assert_eq!(
                decrypt(&v.secret, &key(&v.password), it).unwrap_err(),
                CryptoError::Authentication,
                "iterations {it}"
            );
            assert!(
                started.elapsed().as_millis() < 50,
                "iterations {it} derived"
            );
        }
    }
}
