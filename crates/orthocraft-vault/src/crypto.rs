//! Zero-Knowledge authenticated encryption for `orthocraft-vault`:
//! - `XChaCha20-Poly1305` (256-bit key, 192-bit random nonce, AEAD tag) for all blobs & records
//! - `Argon2id` key derivation for wrapping the Master Key with a human-readable Recovery Key
//! - `macOS Keychain` (`keyring` crate) for transparent local device unlock

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use argon2::Argon2;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::VaultError;

const ENC_MAGIC: &[u8; 8] = b"OCENC001";
const ENC_TEXT_PREFIX: &str = "OCENC1:";
const KEYCHAIN_SERVICE: &str = "org.orthocraft.vault";
const KEYCHAIN_ACCOUNT: &str = "master-key-v1";
const HEADER_FILENAME: &str = "vault.header.json";
const KEYCHAIN_OPTIN_MARKER: &str = "vault.keychain.enabled";
const RECOVERY_ALPHABET: &[u8; 32] = b"ABCDEFGHJKMNPQRSTVWXYZ2345678901";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultHeader {
    pub version: u32,
    pub kdf_salt_b64: String,
    pub wrapped_master_key_b64: String,
    pub key_fingerprint: String,
}

/// Result of reading a vault record/file with backward compatibility, indicating whether
/// the underlying data was stored as legacy unencrypted plaintext.
#[derive(Debug, Clone)]
pub struct CompatRead<T> {
    pub data: T,
    pub was_legacy_plaintext: bool,
}

/// Holds the 256-bit vault Master Key in memory (never stored in plaintext on disk,
/// zeroed automatically on drop via `Zeroizing`).
#[derive(Clone)]
pub struct VaultCrypto {
    master_key: Zeroizing<[u8; 32]>,
    fingerprint: String,
    legacy_plaintext_reads: Arc<AtomicUsize>,
}

impl std::fmt::Debug for VaultCrypto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultCrypto")
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

impl VaultCrypto {
    /// Constructs a `VaultCrypto` directly from a 32-byte key (for tests & recovery).
    pub fn from_raw_key(master_key: [u8; 32]) -> Self {
        let fingerprint = compute_fingerprint(&master_key);
        Self {
            master_key: Zeroizing::new(master_key),
            fingerprint,
            legacy_plaintext_reads: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Number of legacy unencrypted records/files encountered since this vault was unlocked.
    pub fn legacy_plaintext_detected_count(&self) -> usize {
        self.legacy_plaintext_reads.load(Ordering::Relaxed)
    }

    /// Records a legacy plaintext read warning (called by compat readers when an unencrypted
    /// record or media file is encountered inside an encrypted vault).
    pub fn record_legacy_plaintext_warning(&self, context: &str) {
        self.legacy_plaintext_reads.fetch_add(1, Ordering::Relaxed);
        log::warn!(
            target: "orthocraft_vault::crypto",
            "Legacy unencrypted vault data detected ({context}); it will be re-encrypted on save."
        );
    }

    /// Returns true if the user previously opted into automatic OS Keychain unlock for this vault.
    pub fn is_keychain_opted_in(vault_root: &Path) -> bool {
        vault_root.join(KEYCHAIN_OPTIN_MARKER).exists()
    }

    /// Explicitly saves this vault's Master Key into the OS Keychain (macOS Keychain / Windows
    /// Credential Manager / Linux Secret Service) and enables automatic unlock on next open.
    pub fn save_to_keychain(&self, vault_root: &Path) -> Result<(), String> {
        store_key_in_keychain(&self.master_key)?;
        let _ = std::fs::write(vault_root.join(KEYCHAIN_OPTIN_MARKER), b"1");
        Ok(())
    }

    /// Initializes a new encrypted vault WITHOUT touching the OS Keychain automatically, or
    /// unlocks an existing vault via OS Keychain ONLY if the user previously opted in.
    /// Otherwise returns `VaultError::RecoveryKeyRequired` so the UI can ask cleanly.
    pub fn init_or_unlock_opt_in(vault_root: &Path) -> Result<(Self, Option<String>), VaultError> {
        std::fs::create_dir_all(vault_root)?;
        let header_path = vault_root.join(HEADER_FILENAME);
        if header_path.exists() {
            if Self::is_keychain_opted_in(vault_root) {
                Self::init_or_unlock(vault_root)
            } else {
                Err(VaultError::RecoveryKeyRequired)
            }
        } else {
            let (crypto, rk) = Self::create_header_only(vault_root)?;
            Ok((crypto, Some(rk)))
        }
    }

    /// Unlocks an existing vault with the Recovery Key and only stores the Master Key in the
    /// OS Keychain if `save_in_keychain` is true.
    pub fn unlock_with_recovery_key_opt_in(
        vault_root: &Path,
        recovery_key: &str,
        save_in_keychain: bool,
    ) -> Result<Self, VaultError> {
        let crypto = Self::unwrap_header_only(vault_root, recovery_key)?;
        if save_in_keychain {
            let _ = crypto.save_to_keychain(vault_root);
        }
        Ok(crypto)
    }

    /// Unlocks an existing vault using the OS Keychain WITHOUT ever creating a new header
    /// or overwriting an existing Keychain entry. Returns `Err(VaultError::RecoveryKeyRequired)`
    /// if `vault.header.json` is missing or the Keychain key does not match the header.
    pub fn unlock_with_keychain_only(vault_root: &Path) -> Result<Self, VaultError> {
        let header_path = vault_root.join(HEADER_FILENAME);
        if !header_path.exists() {
            return Err(VaultError::RecoveryKeyRequired);
        }
        let header_json = std::fs::read_to_string(&header_path)?;
        let header: VaultHeader = serde_json::from_str(&header_json)?;
        let key = load_key_from_keychain().ok_or(VaultError::RecoveryKeyRequired)?;
        let fp = compute_fingerprint(&key);
        if fp != header.key_fingerprint {
            return Err(VaultError::RecoveryKeyRequired);
        }
        Ok(Self {
            master_key: Zeroizing::new(key),
            fingerprint: fp,
            legacy_plaintext_reads: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Initializes a new encrypted vault or unlocks an existing one via the OS Keychain.
    ///
    /// Returns `(crypto, Some(recovery_key))` ONLY on initial creation so the UI can display
    /// the Recovery Key once to the clinician. On subsequent opens, returns `(crypto, None)`.
    pub fn init_or_unlock(vault_root: &Path) -> Result<(Self, Option<String>), VaultError> {
        std::fs::create_dir_all(vault_root)?;
        let header_path = vault_root.join(HEADER_FILENAME);

        if header_path.exists() {
            let header_json = std::fs::read_to_string(&header_path)?;
            let header: VaultHeader = serde_json::from_str(&header_json)?;
            let key = load_key_from_keychain().ok_or(VaultError::RecoveryKeyRequired)?;
            let fp = compute_fingerprint(&key);
            if fp != header.key_fingerprint {
                return Err(VaultError::RecoveryKeyRequired);
            }
            return Ok((
                Self {
                    master_key: Zeroizing::new(key),
                    fingerprint: fp,
                    legacy_plaintext_reads: Arc::new(AtomicUsize::new(0)),
                },
                None,
            ));
        }

        // First-time initialization: generate 256-bit Master Key + 128-bit Recovery Key
        let (crypto, recovery_key) = Self::create_header_only(vault_root)?;

        // Store Master Key in OS Keychain (macOS Keychain / Credential Manager)
        let _ = store_key_in_keychain(&crypto.master_key);

        Ok((crypto, Some(recovery_key)))
    }

    /// Creates a new `vault.header.json` and returns `(VaultCrypto, recovery_key)` without
    /// touching the OS Keychain (useful for headless workflows and isolated unit tests).
    pub fn create_header_only(vault_root: &Path) -> Result<(Self, String), VaultError> {
        std::fs::create_dir_all(vault_root)?;
        let header_path = vault_root.join(HEADER_FILENAME);

        let mut master_key = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut *master_key);
        let recovery_key = generate_recovery_key();
        let canonical = normalize_recovery_key(&recovery_key);

        let mut salt = [0u8; 16];
        OsRng.fill_bytes(&mut salt);
        let kek = derive_kek(&canonical, &salt)?;
        let wrapped = encrypt_raw(&kek, &*master_key, b"orthocraft-master-key-v1")?;

        let fingerprint = compute_fingerprint(&master_key);
        let header = VaultHeader {
            version: 1,
            kdf_salt_b64: B64.encode(salt),
            wrapped_master_key_b64: B64.encode(wrapped),
            key_fingerprint: fingerprint.clone(),
        };

        let header_bytes = serde_json::to_vec_pretty(&header)?;
        write_atomic(&header_path, &header_bytes)?;

        Ok((
            Self {
                master_key,
                fingerprint,
                legacy_plaintext_reads: Arc::new(AtomicUsize::new(0)),
            },
            recovery_key,
        ))
    }

    /// Unlocks an existing vault using the clinician's Recovery Key (e.g., on a second Mac)
    /// and caches the unwrapped Master Key in the local OS Keychain.
    pub fn unlock_with_recovery_key(
        vault_root: &Path,
        recovery_key: &str,
    ) -> Result<Self, VaultError> {
        let crypto = Self::unwrap_header_only(vault_root, recovery_key)?;
        let _ = store_key_in_keychain(&crypto.master_key);
        Ok(crypto)
    }

    /// Unwraps `vault.header.json` using a Recovery Key without modifying the OS Keychain.
    pub fn unwrap_header_only(vault_root: &Path, recovery_key: &str) -> Result<Self, VaultError> {
        let header_path = vault_root.join(HEADER_FILENAME);
        let header_json = std::fs::read_to_string(&header_path)?;
        let header: VaultHeader = serde_json::from_str(&header_json)?;

        let salt = B64
            .decode(header.kdf_salt_b64.trim())
            .map_err(|_| VaultError::DecryptionFailed)?;
        let wrapped = B64
            .decode(header.wrapped_master_key_b64.trim())
            .map_err(|_| VaultError::DecryptionFailed)?;

        let normalized = normalize_recovery_key(recovery_key);
        let kek = derive_kek(&normalized, &salt)?;
        let raw = decrypt_raw(&kek, &wrapped, b"orthocraft-master-key-v1")?;
        if raw.len() != 32 {
            return Err(VaultError::DecryptionFailed);
        }
        let mut master_key = Zeroizing::new([0u8; 32]);
        master_key.copy_from_slice(&raw);

        let fingerprint = compute_fingerprint(&master_key);
        if fingerprint != header.key_fingerprint {
            return Err(VaultError::DecryptionFailed);
        }

        Ok(Self {
            master_key,
            fingerprint,
            legacy_plaintext_reads: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Encrypts binary bytes with XChaCha20-Poly1305 (`OCENC001` + 24B nonce + ciphertext + 16B tag).
    pub fn encrypt_bytes(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, VaultError> {
        encrypt_raw(&self.master_key, plaintext, aad)
    }

    /// Decrypts `OCENC001` bytes with XChaCha20-Poly1305. Fails on any tampering or wrong key.
    pub fn decrypt_bytes(&self, data: &[u8], aad: &[u8]) -> Result<Vec<u8>, VaultError> {
        decrypt_raw(&self.master_key, data, aad)
    }

    /// Encrypts a UTF-8 string into an `"OCENC1:<base64>"` token for SQLite storage.
    pub fn encrypt_string(&self, plaintext: &str, aad: &[u8]) -> Result<String, VaultError> {
        let enc = self.encrypt_bytes(plaintext.as_bytes(), aad)?;
        Ok(format!("{ENC_TEXT_PREFIX}{}", B64.encode(enc)))
    }

    /// Decrypts an `"OCENC1:<base64>"` string, or returns legacy plaintext with an explicit
    /// warning flag + structured log entry so callers know the record must be re-encrypted.
    pub fn decrypt_string_with_status(
        &self,
        stored: &str,
        aad: &[u8],
    ) -> Result<CompatRead<String>, VaultError> {
        let Some(b64) = stored.strip_prefix(ENC_TEXT_PREFIX) else {
            if !stored.is_empty() {
                let ctx = std::str::from_utf8(aad).unwrap_or("sqlite");
                self.record_legacy_plaintext_warning(ctx);
                return Ok(CompatRead {
                    data: stored.to_string(),
                    was_legacy_plaintext: true,
                });
            }
            return Ok(CompatRead {
                data: String::new(),
                was_legacy_plaintext: false,
            });
        };
        let raw = B64.decode(b64).map_err(|_| VaultError::DecryptionFailed)?;
        let plain = self.decrypt_bytes(&raw, aad)?;
        let text = String::from_utf8(plain).map_err(|_| VaultError::DecryptionFailed)?;
        Ok(CompatRead {
            data: text,
            was_legacy_plaintext: false,
        })
    }

    /// Decrypts an `"OCENC1:<base64>"` string, or returns legacy plaintext unchanged while
    /// logging a warning and incrementing `legacy_plaintext_detected_count()`.
    pub fn decrypt_string_compat(&self, stored: &str, aad: &[u8]) -> Result<String, VaultError> {
        Ok(self.decrypt_string_with_status(stored, aad)?.data)
    }

    /// Encrypts `plaintext` and writes atomically to `dest` (`tmp` → `rename`).
    pub fn write_encrypted_file(
        &self,
        dest: &Path,
        plaintext: &[u8],
        aad: &[u8],
    ) -> Result<(), VaultError> {
        let enc = self.encrypt_bytes(plaintext, aad)?;
        write_atomic(dest, &enc)
    }

    /// Reads a file into RAM, decrypting transparently if it starts with `OCENC001`, or
    /// returning raw bytes with `was_legacy_plaintext = true` + structured warning log.
    pub fn read_file_with_status(
        &self,
        path: &Path,
        aad: &[u8],
    ) -> Result<CompatRead<Vec<u8>>, VaultError> {
        let data = std::fs::read(path)?;
        if is_encrypted_bytes(&data) {
            Ok(CompatRead {
                data: self.decrypt_bytes(&data, aad)?,
                was_legacy_plaintext: false,
            })
        } else {
            let ctx = std::str::from_utf8(aad).unwrap_or("media_file");
            self.record_legacy_plaintext_warning(ctx);
            Ok(CompatRead {
                data,
                was_legacy_plaintext: true,
            })
        }
    }

    /// Reads a file into RAM, decrypting transparently if it starts with `OCENC001`
    /// (or returning raw bytes for legacy unencrypted files with a logged warning).
    pub fn read_file_compat(&self, path: &Path, aad: &[u8]) -> Result<Vec<u8>, VaultError> {
        Ok(self.read_file_with_status(path, aad)?.data)
    }
}

pub fn is_encrypted_bytes(data: &[u8]) -> bool {
    data.len() >= 8 + 24 + 16 && &data[0..8] == ENC_MAGIC
}

pub fn sha256_hex_prefix(data: &[u8], hex_chars: usize) -> String {
    let digest = Sha256::digest(data);
    let mut s = String::with_capacity(hex_chars);
    for b in digest {
        if s.len() >= hex_chars {
            break;
        }
        s.push_str(&format!("{b:02x}"));
    }
    s.truncate(hex_chars);
    s
}

fn compute_fingerprint(key: &[u8; 32]) -> String {
    sha256_hex_prefix(key, 12)
}

fn generate_recovery_key() -> String {
    // 24 characters from 32-symbol alphabet = 120 bits of entropy, formatted as OC-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX
    let mut raw = [0u8; 24];
    OsRng.fill_bytes(&mut raw);
    let mut out = String::from("OC");
    for (i, b) in raw.iter().enumerate() {
        if i % 4 == 0 {
            out.push('-');
        }
        out.push(RECOVERY_ALPHABET[(b & 31) as usize] as char);
    }
    out
}

/// Normalizes user-typed Recovery Keys into the canonical `OC-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`
/// form used by Argon2id KDF derivation:
/// - strips all whitespace and hyphens
/// - converts to ASCII uppercase
/// - accepts keys with or without the leading `"OC"` prefix
pub fn normalize_recovery_key(input: &str) -> String {
    let stripped: String = input
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();

    let payload = if stripped.len() == 26 && stripped.starts_with("OC") {
        &stripped[2..]
    } else if stripped.len() == 24 {
        stripped.as_str()
    } else {
        return input.trim().to_ascii_uppercase();
    };

    let mut canonical = String::with_capacity(32);
    canonical.push_str("OC");
    for (i, ch) in payload.chars().enumerate() {
        if i % 4 == 0 {
            canonical.push('-');
        }
        canonical.push(ch);
    }
    canonical
}

fn derive_kek(recovery_key: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::default()
        .hash_password_into(recovery_key.as_bytes(), salt, &mut *out)
        .map_err(|_| VaultError::DecryptionFailed)?;
    Ok(out)
}

fn encrypt_raw(key: &[u8; 32], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, VaultError> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce_bytes = [0u8; 24];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = XNonce::from_slice(&nonce_bytes);

    let ct = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| VaultError::EncryptionFailed)?;

    let mut out = Vec::with_capacity(8 + 24 + ct.len());
    out.extend_from_slice(ENC_MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn decrypt_raw(key: &[u8; 32], data: &[u8], aad: &[u8]) -> Result<Vec<u8>, VaultError> {
    if !is_encrypted_bytes(data) {
        return Err(VaultError::DecryptionFailed);
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = XNonce::from_slice(&data[8..32]);
    cipher
        .decrypt(
            nonce,
            Payload {
                msg: &data[32..],
                aad,
            },
        )
        .map_err(|_| VaultError::DecryptionFailed)
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    use std::io::Write as _;
    use std::sync::atomic::AtomicU64;
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let fname = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("vault_file");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dest.with_file_name(format!("{fname}.tmp_{}_{seq}", std::process::id()));

    let write_res = (|| -> Result<(), std::io::Error> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }

    if let Err(first_err) = std::fs::rename(&tmp, dest) {
        if dest.exists() {
            let _ = std::fs::remove_file(dest);
            if let Err(second_err) = std::fs::rename(&tmp, dest) {
                let _ = std::fs::remove_file(&tmp);
                return Err(second_err.into());
            }
        } else {
            let _ = std::fs::remove_file(&tmp);
            return Err(first_err.into());
        }
    }
    Ok(())
}

fn store_key_in_keychain(key: &[u8; 32]) -> Result<(), String> {
    let entry =
        keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|e| e.to_string())?;
    entry
        .set_password(&B64.encode(key))
        .map_err(|e| e.to_string())
}

fn load_key_from_keychain() -> Option<[u8; 32]> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).ok()?;
    let b64 = entry.get_password().ok()?;
    let raw = B64.decode(b64.trim()).ok()?;
    if raw.len() != 32 {
        return None;
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&raw);
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_key_normalization_accepts_flexible_user_typing() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("orthocraft_rk_norm_{unique}"));

        let (created, rk) = VaultCrypto::create_header_only(&dir).unwrap();
        let no_dashes = rk.replace('-', "");
        let no_prefix = rk.trim_start_matches("OC-").replace('-', "");
        let spaced_lower = format!(
            "  oc  {}  ",
            no_prefix
                .as_bytes()
                .chunks(4)
                .map(|c| std::str::from_utf8(c).unwrap().to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join("  ")
        );

        for variant in [
            rk.as_str(),
            &rk.to_ascii_lowercase(),
            &no_dashes,
            &no_dashes.to_ascii_lowercase(),
            &no_prefix,
            &no_prefix.to_ascii_lowercase(),
            &spaced_lower,
        ] {
            let unlocked = VaultCrypto::unwrap_header_only(&dir, variant)
                .unwrap_or_else(|_| panic!("failed to unlock with variant: {variant:?}"));
            assert_eq!(unlocked.fingerprint(), created.fingerprint());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preexisting_canonical_header_fixture_remains_compatible() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("orthocraft_rk_fixture_{unique}"));
        std::fs::create_dir_all(&dir).unwrap();

        // Fixture created with the exact original v1 format (canonical hyphenated key, fixed salt & master key)
        let canonical_key = "OC-ABCD-EFGH-JKMN-PQRS-TVWX-2345";
        let master_key = [0x5Au8; 32];
        let salt = [0x11u8; 16];
        let mut legacy_kek = [0u8; 32];
        Argon2::default()
            .hash_password_into(canonical_key.as_bytes(), &salt, &mut legacy_kek)
            .unwrap();
        let wrapped = encrypt_raw(&legacy_kek, &master_key, b"orthocraft-master-key-v1").unwrap();
        let expected_fp = compute_fingerprint(&master_key);

        let fixture_json = serde_json::json!({
            "version": 1,
            "kdf_salt_b64": B64.encode(salt),
            "wrapped_master_key_b64": B64.encode(wrapped),
            "key_fingerprint": expected_fp
        });
        std::fs::write(
            dir.join(HEADER_FILENAME),
            serde_json::to_vec_pretty(&fixture_json).unwrap(),
        )
        .unwrap();

        // Must unlock with original canonical key AND with relaxed user input
        let u1 = VaultCrypto::unwrap_header_only(&dir, canonical_key).unwrap();
        assert_eq!(u1.fingerprint(), expected_fp);

        let u2 = VaultCrypto::unwrap_header_only(&dir, "abcd efgh jkmnpqrs tvwx2345").unwrap();
        assert_eq!(u2.fingerprint(), expected_fp);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
