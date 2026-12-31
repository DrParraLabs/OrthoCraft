//! `orthocraft-vault` — Local-only, opt-in SQLite case & patient storage.
//!
//! Nothing is written to disk in Quick Analysis (no active patient). Once a patient case
//! is created/selected, visits, clinical media (STL, radiographs, photos), segmentation cache,
//! and work-in-progress edits are stored locally on disk (never uploaded to external servers).
//! Stores patients, clinical visits (Inicial / Control / Final), 3D/2D analysis snapshots,
//! and non-destructive clinical photography edits (8 standard orthodontic views).

pub mod bundle;
pub mod crypto;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use bundle::{
    export_vault_bundle, import_vault_bundle, resolve_vault_path, to_vault_relative_path,
};
pub use crypto::{CompatRead, VaultCrypto, is_encrypted_bytes, sha256_hex_prefix};

/// Stores raw clinical media bytes encrypted with `XChaCha20-Poly1305` inside
/// `<vault_root>/patients/patient_<id>/<subdir>/<sha256_prefix>.enc`.
/// Even the original filename is hidden on disk.
pub fn store_patient_media_bytes_encrypted(
    vault_root: &Path,
    crypto: &VaultCrypto,
    patient_id: i64,
    subdir: &str,
    plaintext_bytes: &[u8],
) -> Result<PathBuf, VaultError> {
    let dest_dir = vault_root
        .join("patients")
        .join(format!("patient_{patient_id}"))
        .join(subdir);
    std::fs::create_dir_all(&dest_dir)?;
    let hash = sha256_hex_prefix(plaintext_bytes, 16);
    let dest = dest_dir.join(format!("{hash}.enc"));
    if !dest.exists() {
        let aad = format!("patient:{patient_id}:{subdir}");
        crypto.write_encrypted_file(&dest, plaintext_bytes, aad.as_bytes())?;
    }
    Ok(dest)
}

/// Reads a clinical media file into RAM, transparently decrypting `OCENC001` `.enc` blobs
/// if `crypto` is provided, or returning raw bytes for legacy unencrypted files (recording a
/// warning when an encrypted vault reads an unencrypted legacy file).
pub fn read_patient_media_bytes(
    path: &Path,
    crypto: Option<&VaultCrypto>,
    patient_id: Option<i64>,
    subdir: &str,
) -> Result<Vec<u8>, VaultError> {
    let data = std::fs::read(path)?;
    if is_encrypted_bytes(&data) {
        let c = crypto.ok_or(VaultError::RecoveryKeyRequired)?;
        let aad = match patient_id {
            Some(pid) => format!("patient:{pid}:{subdir}"),
            None => String::new(),
        };
        c.decrypt_bytes(&data, aad.as_bytes())
    } else {
        if let Some(c) = crypto {
            c.record_legacy_plaintext_warning(&format!("media:{subdir}"));
        }
        Ok(data)
    }
}

/// Copies a clinical media file (STL, lateral cephalogram, or photograph) into the
/// patient's local vault directory (`<vault_root>/patients/patient_<id>/<subdir>/<filename>`).
/// If the file is already inside that directory, returns its path unchanged without re-copying.
pub fn store_patient_media(
    vault_root: &Path,
    patient_id: i64,
    subdir: &str,
    source: &Path,
) -> Result<PathBuf, VaultError> {
    let dest_dir = vault_root
        .join("patients")
        .join(format!("patient_{patient_id}"))
        .join(subdir);
    if source.starts_with(&dest_dir) {
        return Ok(source.to_path_buf());
    }
    std::fs::create_dir_all(&dest_dir)?;
    let bytes = std::fs::read(source)?;
    let hash = sha256_hex_prefix(&bytes, 12);
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("bin");
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let dest = dest_dir.join(format!("{stem}_{hash}.{ext}"));
    if !dest.exists() {
        std::fs::write(&dest, bytes)?;
    }
    Ok(dest)
}

/// Removes the local media directory belonging to a deleted patient (best-effort).
pub fn delete_patient_media(vault_root: &Path, patient_id: i64) {
    let dir = vault_root
        .join("patients")
        .join(format!("patient_{patient_id}"));
    if dir.exists() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

const SEG_CACHE_MAGIC: &[u8; 8] = b"OCSEG001";

/// Saves per-triangle FDI segmentation labels for a patient's arch (encrypted when `crypto` is active)
/// so `iMeshSegNet` does not need to re-run when reopening the patient visit.
pub fn save_arch_segmentation_cache(
    vault_root: &Path,
    crypto: Option<&VaultCrypto>,
    patient_id: i64,
    arch_key: &str,
    triangle_labels: &[u8],
) -> Result<PathBuf, VaultError> {
    let dest_dir = vault_root
        .join("patients")
        .join(format!("patient_{patient_id}"))
        .join("stl");
    std::fs::create_dir_all(&dest_dir)?;
    let dest = dest_dir.join(format!("{arch_key}.seg.bin"));
    let mut buf = Vec::with_capacity(16 + triangle_labels.len());
    buf.extend_from_slice(SEG_CACHE_MAGIC);
    buf.extend_from_slice(&(triangle_labels.len() as u64).to_le_bytes());
    buf.extend_from_slice(triangle_labels);
    if let Some(c) = crypto {
        let aad = format!("patient:{patient_id}:seg:{arch_key}");
        c.write_encrypted_file(&dest, &buf, aad.as_bytes())?;
    } else {
        std::fs::write(&dest, buf)?;
    }
    Ok(dest)
}

/// Loads cached per-triangle FDI segmentation labels (decrypting transparently if encrypted).
pub fn load_arch_segmentation_cache(
    vault_root: &Path,
    crypto: Option<&VaultCrypto>,
    patient_id: i64,
    arch_key: &str,
    expected_triangles: usize,
) -> Option<Vec<u8>> {
    let path = vault_root
        .join("patients")
        .join(format!("patient_{patient_id}"))
        .join("stl")
        .join(format!("{arch_key}.seg.bin"));
    let raw = std::fs::read(&path).ok()?;
    let data = if is_encrypted_bytes(&raw) {
        let aad = format!("patient:{patient_id}:seg:{arch_key}");
        crypto?.decrypt_bytes(&raw, aad.as_bytes()).ok()?
    } else {
        raw
    };
    if data.len() < 16 || &data[0..8] != SEG_CACHE_MAGIC {
        return None;
    }
    let count = u64::from_le_bytes(data[8..16].try_into().ok()?) as usize;
    if count != expected_triangles || data.len() != 16 + count {
        return None;
    }
    Some(data[16..].to_vec())
}

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("Error de base de datos SQLite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("Error serializando datos del caso: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Error I/O creando carpeta del vault: {0}")]
    Io(#[from] std::io::Error),
    #[error("Error cifrando datos del vault")]
    EncryptionFailed,
    #[error("Error descifrando datos del vault (clave incorrecta o archivo alterado)")]
    DecryptionFailed,
    #[error("Se requiere la Clave de Recuperación para desbloquear este vault cifrado")]
    RecoveryKeyRequired,
    #[error("La edad debe estar entre 0 y 120 años (valor recibido: {0})")]
    InvalidAge(u8),
}

/// Returns `(year, month, day)` in UTC for the current system clock using Howard Hinnant's
/// `civil_from_days` algorithm (zero external date dependencies).
pub fn today_ymd() -> (i32, u8, u8) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u8, d as u8)
}

/// Returns the number of days in `month` (`1..=12`) for the given Gregorian `year`.
pub fn days_in_month(year: i32, month: u8) -> u8 {
    let is_leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap => 29,
        2 => 28,
        _ => 0,
    }
}

/// Computes completed years of age from a `(year, month, day)` date of birth relative to `today`,
/// validating that the date is real, not in the future, and within `0..=120` years.
pub fn compute_age_from_dob(
    year: i32,
    month: u8,
    day: u8,
    today: (i32, u8, u8),
) -> Result<u8, String> {
    let max_d = days_in_month(year, month);
    if max_d == 0 || day == 0 || day > max_d {
        return Err("Fecha de nacimiento inválida.".to_string());
    }
    if (year, month, day) > today {
        return Err("La fecha de nacimiento no puede ser futura.".to_string());
    }
    let mut age = today.0 - year;
    if (today.1, today.2) < (month, day) {
        age -= 1;
    }
    if !(0..=120).contains(&age) {
        return Err("La edad debe estar entre 0 y 120 años.".to_string());
    }
    Ok(age as u8)
}

/// Validates an optional patient age input string (must be empty or an integer in `0..=120`).
pub fn validate_patient_age(raw: &str) -> Result<Option<u8>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<i64>() {
        Ok(n) if (0..=120).contains(&n) => Ok(Some(n as u8)),
        _ => Err("La edad debe estar entre 0 y 120 años.".to_string()),
    }
}

/// Standard 9-view clinical orthodontic photography slots (4 extraoral + 5 intraoral cross).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PhotoSlot {
    ExtraoralFrontalRest,
    ExtraoralFrontalSmile,
    ExtraoralProfile34,
    ExtraoralProfile,
    IntraoralFrontal,
    IntraoralRightLateral,
    IntraoralLeftLateral,
    IntraoralUpperOcclusal,
    IntraoralLowerOcclusal,
}

pub const ALL_PHOTO_SLOTS: [PhotoSlot; 9] = [
    PhotoSlot::ExtraoralFrontalRest,
    PhotoSlot::ExtraoralFrontalSmile,
    PhotoSlot::ExtraoralProfile,
    PhotoSlot::ExtraoralProfile34,
    PhotoSlot::IntraoralFrontal,
    PhotoSlot::IntraoralRightLateral,
    PhotoSlot::IntraoralLeftLateral,
    PhotoSlot::IntraoralUpperOcclusal,
    PhotoSlot::IntraoralLowerOcclusal,
];

impl PhotoSlot {
    pub fn label(self) -> &'static str {
        match self {
            Self::ExtraoralFrontalRest => "Extraoral Frontal (Reposo)",
            Self::ExtraoralFrontalSmile => "Extraoral Frontal (Sonrisa)",
            Self::ExtraoralProfile34 => "Extraoral Perfil 3/4",
            Self::ExtraoralProfile => "Extraoral Perfil",
            Self::IntraoralFrontal => "Intraoral Frontal",
            Self::IntraoralRightLateral => "Intraoral Lateral Der.",
            Self::IntraoralLeftLateral => "Intraoral Lateral Izq.",
            Self::IntraoralUpperOcclusal => "Oclusal Superior",
            Self::IntraoralLowerOcclusal => "Oclusal Inferior",
        }
    }

    pub fn is_extraoral(self) -> bool {
        matches!(
            self,
            Self::ExtraoralFrontalRest
                | Self::ExtraoralFrontalSmile
                | Self::ExtraoralProfile34
                | Self::ExtraoralProfile
        )
    }
}

/// Non-destructive clinical photo adjustments stored per photo slot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoEditRecord {
    pub path: String,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    /// Rotation in 90-degree increments (`0, 90, 180, 270`).
    pub rotate_90_steps: u8,
    /// Fine straightening rotation in degrees (e.g. from YuNet interpupillary leveling).
    #[serde(default)]
    pub fine_angle_deg: f32,
    /// Optional non-destructive normalized crop `[x, y, w, h]` in `0.0..=1.0`.
    #[serde(default)]
    pub crop_rect: Option<[f32; 4]>,
    pub brightness: f32,
    pub contrast: f32,
    /// Optional portrait studio background mode (`0` = Original, `1` = Blanco clínico,
    /// `2` = Gris neutro, `3` = Estudio oscuro) powered by optional `Xenova/modnet` ONNX.
    #[serde(default)]
    pub bg_mode: u8,
}

impl Default for PhotoEditRecord {
    fn default() -> Self {
        Self {
            path: String::new(),
            flip_horizontal: false,
            flip_vertical: false,
            rotate_90_steps: 0,
            fine_angle_deg: 0.0,
            crop_rect: None,
            brightness: 0.0,
            contrast: 1.0,
            bg_mode: 0,
        }
    }
}

/// Patient demographic record (minimal clinical metadata).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatientRecord {
    pub id: i64,
    pub code_or_name: String,
    pub age_years: Option<u8>,
    pub notes: String,
}

/// Clinical visit / stage record belonging to a patient.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisitRecord {
    pub id: i64,
    pub patient_id: i64,
    pub label: String,
    pub date_iso: String,
}

/// Complete serializable snapshot of a clinical visit (3D + 2D Ceph + 8 Photos).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VisitSnapshot {
    pub upper_stl_path: Option<String>,
    pub lower_stl_path: Option<String>,
    pub upper_intercanine_mm: Option<f64>,
    pub lower_intercanine_mm: Option<f64>,
    pub upper_intermolar_mm: Option<f64>,
    pub lower_intermolar_mm: Option<f64>,
    pub upper_available_mm: f64,
    pub upper_required_mm: f64,
    pub lower_available_mm: f64,
    pub lower_required_mm: f64,
    pub bolton_u6: f64,
    pub bolton_l6: f64,
    pub bolton_u12: f64,
    pub bolton_l12: f64,
    pub ceph_image_path: Option<String>,
    pub ceph_pixels_per_mm: Option<f64>,
    pub ceph_landmarks: HashMap<String, [f64; 2]>,
    #[serde(default)]
    pub panoramic_image_path: Option<String>,
    #[serde(default)]
    pub frontal_pa_image_path: Option<String>,
    pub photos: HashMap<PhotoSlot, PhotoEditRecord>,
    /// All imported session photos (portable relative paths to encrypted `.enc` blobs) so the
    /// folder Mini-Visor (`⇄`) stays available after reopening the patient visit.
    #[serde(default)]
    pub photo_pool: Vec<String>,
    /// External reference path (relative to configured `dicom_root_dir` when inside it, or
    /// absolute) to a CBCT/DICOM file or series folder. Heavy DICOM bytes are never copied into
    /// the encrypted vault.
    #[serde(default)]
    pub dicom_ref_path: Option<String>,
}

/// Local SQLite patient & visit vault (with transparent XChaCha20-Poly1305 encryption at rest).
pub struct PatientVault {
    conn: Connection,
    crypto: Option<VaultCrypto>,
}

impl PatientVault {
    pub fn open_file(path: &Path) -> Result<Self, VaultError> {
        Self::open_file_with_crypto(path, None)
    }

    pub fn open_encrypted_file(path: &Path, crypto: VaultCrypto) -> Result<Self, VaultError> {
        let vault = Self::open_file_with_crypto(path, Some(crypto))?;
        vault.verify_crypto_against_existing_rows()?;
        vault.migrate_plaintext_rows()?;
        Ok(vault)
    }

    fn open_file_with_crypto(path: &Path, crypto: Option<VaultCrypto>) -> Result<Self, VaultError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 3000;")?;
        let vault = Self { conn, crypto };
        vault.init_schema()?;
        Ok(vault)
    }

    pub fn open_in_memory() -> Result<Self, VaultError> {
        let conn = Connection::open_in_memory()?;
        let vault = Self { conn, crypto: None };
        vault.init_schema()?;
        Ok(vault)
    }

    pub fn open_in_memory_encrypted(crypto: VaultCrypto) -> Result<Self, VaultError> {
        let conn = Connection::open_in_memory()?;
        let vault = Self {
            conn,
            crypto: Some(crypto),
        };
        vault.init_schema()?;
        Ok(vault)
    }

    pub fn crypto(&self) -> Option<&VaultCrypto> {
        self.crypto.as_ref()
    }

    /// Flushes any pending SQLite WAL frames into `vault.db` before exporting a backup bundle.
    pub fn checkpoint(&self) -> Result<(), VaultError> {
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |_row| Ok(()))?;
        Ok(())
    }

    /// Validates that `self.crypto` can decrypt at least one existing encrypted row before any
    /// plaintext migration runs, so a mismatched key fails fast instead of splitting `vault.db`.
    fn verify_crypto_against_existing_rows(&self) -> Result<(), VaultError> {
        let Some(ref crypto) = self.crypto else {
            return Ok(());
        };
        if let Ok(enc_name) = self.conn.query_row(
            "SELECT code_or_name FROM patients WHERE code_or_name LIKE 'OCENC1:%' LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        ) {
            crypto.decrypt_string_compat(&enc_name, b"patient:name")?;
            return Ok(());
        }
        if let Ok(enc_notes) = self.conn.query_row(
            "SELECT notes FROM patients WHERE notes LIKE 'OCENC1:%' LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        ) {
            crypto.decrypt_string_compat(&enc_notes, b"patient:notes")?;
            return Ok(());
        }
        if let Ok(enc_snap) = self.conn.query_row(
            "SELECT snapshot_json FROM visits WHERE snapshot_json LIKE 'OCENC1:%' LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        ) {
            crypto.decrypt_string_compat(&enc_snap, b"visit:snapshot")?;
        }
        Ok(())
    }

    /// Transparently re-encrypts any legacy plaintext rows in `patients` and `visits` once unlocked.
    fn migrate_plaintext_rows(&self) -> Result<(), VaultError> {
        let Some(ref crypto) = self.crypto else {
            return Ok(());
        };
        let mut stmt = self
            .conn
            .prepare("SELECT id, code_or_name, notes FROM patients")?;
        let patients: Vec<(i64, String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut vstmt = self.conn.prepare("SELECT id, snapshot_json FROM visits")?;
        let visits: Vec<(i64, String)> = vstmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(vstmt);

        let tx = self.conn.unchecked_transaction()?;
        for (id, name, notes) in patients {
            let name_plain = !name.starts_with("OCENC1:");
            let notes_plain = !notes.is_empty() && !notes.starts_with("OCENC1:");
            if name_plain || notes_plain {
                let enc_name = if name_plain {
                    crypto.encrypt_string(&name, b"patient:name")?
                } else {
                    name
                };
                let enc_notes = if notes_plain {
                    crypto.encrypt_string(&notes, b"patient:notes")?
                } else {
                    notes
                };
                tx.execute(
                    "UPDATE patients SET code_or_name = ?1, notes = ?2 WHERE id = ?3",
                    params![enc_name, enc_notes, id],
                )?;
            }
        }

        for (vid, js) in visits {
            if !js.starts_with("OCENC1:") {
                let enc_js = crypto.encrypt_string(&js, b"visit:snapshot")?;
                tx.execute(
                    "UPDATE visits SET snapshot_json = ?1 WHERE id = ?2",
                    params![enc_js, vid],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn init_schema(&self) -> Result<(), VaultError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS patients (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                code_or_name TEXT NOT NULL,
                age_years INTEGER,
                notes TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS visits (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                patient_id INTEGER NOT NULL,
                label TEXT NOT NULL,
                date_iso TEXT NOT NULL,
                snapshot_json TEXT NOT NULL DEFAULT '{}',
                FOREIGN KEY(patient_id) REFERENCES patients(id) ON DELETE CASCADE
            );",
        )?;
        Ok(())
    }

    pub fn create_patient(
        &self,
        code_or_name: &str,
        age_years: Option<u8>,
        notes: &str,
    ) -> Result<i64, VaultError> {
        if let Some(a) = age_years
            && a > 120
        {
            return Err(VaultError::InvalidAge(a));
        }
        let name_val = match self.crypto {
            Some(ref c) => c.encrypt_string(code_or_name.trim(), b"patient:name")?,
            None => code_or_name.trim().to_string(),
        };
        let notes_val = match self.crypto {
            Some(ref c) => c.encrypt_string(notes.trim(), b"patient:notes")?,
            None => notes.trim().to_string(),
        };
        self.conn.execute(
            "INSERT INTO patients (code_or_name, age_years, notes) VALUES (?1, ?2, ?3)",
            params![name_val, age_years.map(|a| a as i64), notes_val],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_patients(&self) -> Result<Vec<PatientRecord>, VaultError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, code_or_name, age_years, notes FROM patients ORDER BY id DESC")?;
        let raw_rows: Vec<(i64, String, Option<i64>, String)> = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(raw_rows.len());
        for (id, raw_name, age, raw_notes) in raw_rows {
            let code_or_name = match self.crypto {
                Some(ref c) => c.decrypt_string_compat(&raw_name, b"patient:name")?,
                None => raw_name,
            };
            let notes = match self.crypto {
                Some(ref c) => c.decrypt_string_compat(&raw_notes, b"patient:notes")?,
                None => raw_notes,
            };
            out.push(PatientRecord {
                id,
                code_or_name,
                age_years: age.and_then(|a| u8::try_from(a).ok()),
                notes,
            });
        }
        Ok(out)
    }

    pub fn delete_patient(&self, patient_id: i64) -> Result<(), VaultError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM visits WHERE patient_id = ?1",
            params![patient_id],
        )?;
        tx.execute("DELETE FROM patients WHERE id = ?1", params![patient_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn create_visit(
        &self,
        patient_id: i64,
        label: &str,
        date_iso: &str,
        snapshot: &VisitSnapshot,
    ) -> Result<i64, VaultError> {
        let json = serde_json::to_string(snapshot)?;
        let stored = match self.crypto {
            Some(ref c) => c.encrypt_string(&json, b"visit:snapshot")?,
            None => json,
        };
        self.conn.execute(
            "INSERT INTO visits (patient_id, label, date_iso, snapshot_json) VALUES (?1, ?2, ?3, ?4)",
            params![patient_id, label.trim(), date_iso.trim(), stored],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_visits(&self, patient_id: i64) -> Result<Vec<VisitRecord>, VaultError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, patient_id, label, date_iso FROM visits WHERE patient_id = ?1 ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![patient_id], |row| {
            Ok(VisitRecord {
                id: row.get(0)?,
                patient_id: row.get(1)?,
                label: row.get(2)?,
                date_iso: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn save_visit_snapshot(
        &self,
        visit_id: i64,
        snapshot: &VisitSnapshot,
    ) -> Result<(), VaultError> {
        let json = serde_json::to_string(snapshot)?;
        let stored = match self.crypto {
            Some(ref c) => c.encrypt_string(&json, b"visit:snapshot")?,
            None => json,
        };
        self.conn.execute(
            "UPDATE visits SET snapshot_json = ?1 WHERE id = ?2",
            params![stored, visit_id],
        )?;
        Ok(())
    }

    pub fn load_visit_snapshot(&self, visit_id: i64) -> Result<VisitSnapshot, VaultError> {
        let stored: String = self.conn.query_row(
            "SELECT snapshot_json FROM visits WHERE id = ?1",
            params![visit_id],
            |row| row.get(0),
        )?;
        let json = match self.crypto {
            Some(ref c) => c.decrypt_string_compat(&stored, b"visit:snapshot")?,
            None => stored,
        };
        Ok(serde_json::from_str(&json)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_creates_patient_and_persists_visit_snapshot() {
        let vault = PatientVault::open_in_memory().expect("in-memory sqlite");
        let pid = vault
            .create_patient("Paciente Demo 01", Some(16), "Clase I")
            .unwrap();
        let patients = vault.list_patients().unwrap();
        assert_eq!(patients.len(), 1);
        assert_eq!(patients[0].code_or_name, "Paciente Demo 01");

        let mut snap = VisitSnapshot {
            bolton_u6: 46.0,
            bolton_l6: 35.5,
            ..Default::default()
        };
        snap.ceph_landmarks.insert("PT".into(), [245.0, 260.0]);
        snap.photos.insert(
            PhotoSlot::IntraoralUpperOcclusal,
            PhotoEditRecord {
                path: "/tmp/oclusal.jpg".into(),
                flip_vertical: true,
                ..Default::default()
            },
        );

        let vid = vault
            .create_visit(pid, "Inicial", "2026-12-26", &snap)
            .unwrap();
        let loaded = vault.load_visit_snapshot(vid).unwrap();
        assert!((loaded.bolton_u6 - 46.0).abs() < 1e-6);
        assert_eq!(loaded.ceph_landmarks.get("PT"), Some(&[245.0, 260.0]));
        assert!(loaded.photos[&PhotoSlot::IntraoralUpperOcclusal].flip_vertical);
    }

    #[test]
    fn encrypted_vault_hides_plaintext_and_roundtrips() {
        let crypto = VaultCrypto::from_raw_key([0x42; 32]);
        let vault = PatientVault::open_in_memory_encrypted(crypto).unwrap();
        let pid = vault
            .create_patient("Paciente Secreto", Some(19), "Apiñamiento severo")
            .unwrap();

        // Raw SQLite cell MUST be ciphertext, never plaintext
        let raw_name: String = vault
            .conn
            .query_row(
                "SELECT code_or_name FROM patients WHERE id = ?1",
                params![pid],
                |r| r.get(0),
            )
            .unwrap();
        assert!(raw_name.starts_with("OCENC1:"));
        assert!(!raw_name.contains("Paciente"));

        let list = vault.list_patients().unwrap();
        assert_eq!(list[0].code_or_name, "Paciente Secreto");
        assert_eq!(list[0].notes, "Apiñamiento severo");

        let snap = VisitSnapshot {
            bolton_u6: 46.5,
            ..Default::default()
        };
        let vid = vault
            .create_visit(pid, "Inicial", "2026-12-26", &snap)
            .unwrap();
        let raw_snap: String = vault
            .conn
            .query_row(
                "SELECT snapshot_json FROM visits WHERE id = ?1",
                params![vid],
                |r| r.get(0),
            )
            .unwrap();
        assert!(raw_snap.starts_with("OCENC1:"));
        assert!(!raw_snap.contains("46.5"));

        let loaded = vault.load_visit_snapshot(vid).unwrap();
        assert!((loaded.bolton_u6 - 46.5).abs() < 1e-6);
    }

    #[test]
    fn crypto_detects_tampering_and_wrong_aad() {
        let crypto = VaultCrypto::from_raw_key([0x77; 32]);
        let mut enc = crypto
            .encrypt_bytes(b"datos clinicos sensibles", b"patient:1:stl")
            .unwrap();
        assert!(is_encrypted_bytes(&enc));

        // Valid decrypt
        let dec = crypto.decrypt_bytes(&enc, b"patient:1:stl").unwrap();
        assert_eq!(dec, b"datos clinicos sensibles");

        // Wrong AAD must fail
        assert!(crypto.decrypt_bytes(&enc, b"patient:2:stl").is_err());

        // Single bit-flip tampering must fail
        let last = enc.len() - 1;
        enc[last] ^= 0x01;
        assert!(crypto.decrypt_bytes(&enc, b"patient:1:stl").is_err());
    }

    #[test]
    fn recovery_key_wraps_and_unwraps_header_roundtrip() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("orthocraft_vault_test_{unique}"));

        let (created, recovery_key) = VaultCrypto::create_header_only(&dir).unwrap();
        assert!(recovery_key.starts_with("OC-"));

        // Case-insensitive + whitespace-tolerant recovery unwrap
        let noisy_key = format!("  {}  ", recovery_key.to_lowercase());
        let restored = VaultCrypto::unwrap_header_only(&dir, &noisy_key).unwrap();
        assert_eq!(created.fingerprint(), restored.fingerprint());

        // Cross-decrypt between created and restored instances
        let ct = created.encrypt_bytes(b"stl-mesh-data", b"aad").unwrap();
        let pt = restored.decrypt_bytes(&ct, b"aad").unwrap();
        assert_eq!(pt, b"stl-mesh-data");

        // Wrong recovery key must fail
        assert!(VaultCrypto::unwrap_header_only(&dir, "OC-AAAA-BBBB-CCCC-DDDD-EEEE-FFFF").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_and_legacy_vault_paths_resolve_cross_platform() {
        let root = PathBuf::from("/tmp/orthocraft_root");
        let abs = root
            .join("patients")
            .join("patient_7")
            .join("photos")
            .join("deadbeef.enc");
        let rel = to_vault_relative_path(&root, &abs);
        assert_eq!(rel, "patients/patient_7/photos/deadbeef.enc");

        // Resolve POSIX relative path
        assert_eq!(resolve_vault_path(&root, &rel), abs);

        // Legacy macOS absolute path from another user resolves cleanly into new root
        let mac_legacy = "/Users/otro_doctor/Library/Application Support/OrthoCraft/patients/patient_7/photos/deadbeef.enc";
        assert_eq!(resolve_vault_path(&root, mac_legacy), abs);

        // Legacy Windows absolute path resolves cleanly into new root
        let win_legacy =
            r"C:\Users\clinica\AppData\Local\OrthoCraft\patients\patient_7\photos\deadbeef.enc";
        assert_eq!(resolve_vault_path(&root, win_legacy), abs);
    }

    #[test]
    fn export_and_import_orthovault_bundle_roundtrips_with_recovery_key() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let src_root = std::env::temp_dir().join(format!("orthocraft_export_src_{unique}"));
        let dst_root = std::env::temp_dir().join(format!("orthocraft_export_dst_{unique}"));
        let bundle_path =
            std::env::temp_dir().join(format!("orthocraft_backup_{unique}.orthovault"));

        // Machine A: create encrypted vault + patient + encrypted media + visit with relative path
        let (crypto_a, recovery_key) = VaultCrypto::create_header_only(&src_root).unwrap();
        let vault_a =
            PatientVault::open_encrypted_file(&src_root.join("vault.db"), crypto_a.clone())
                .unwrap();
        let pid = vault_a
            .create_patient("Paciente Portable", Some(24), "Clase II")
            .unwrap();
        let enc_photo = store_patient_media_bytes_encrypted(
            &src_root,
            &crypto_a,
            pid,
            "photos",
            b"fake-jpg-bytes",
        )
        .unwrap();
        let rel_photo = to_vault_relative_path(&src_root, &enc_photo);
        let mut snap = VisitSnapshot::default();
        snap.photos.insert(
            PhotoSlot::ExtraoralFrontalRest,
            PhotoEditRecord {
                path: rel_photo.clone(),
                ..Default::default()
            },
        );
        let vid = vault_a
            .create_visit(pid, "Inicial", "2026-12-26", &snap)
            .unwrap();
        vault_a.checkpoint().unwrap();
        drop(vault_a);

        // Export to single .orthovault file
        let exported = export_vault_bundle(&src_root, &bundle_path).unwrap();
        assert_eq!(exported, 3); // vault.header.json, vault.db, 1 encrypted photo

        // Machine B: import into brand-new directory and unlock with Recovery Key
        let imported = import_vault_bundle(&bundle_path, &dst_root).unwrap();
        assert_eq!(imported, 3);

        let crypto_b = VaultCrypto::unwrap_header_only(&dst_root, &recovery_key).unwrap();
        let vault_b =
            PatientVault::open_encrypted_file(&dst_root.join("vault.db"), crypto_b.clone())
                .unwrap();
        let patients = vault_b.list_patients().unwrap();
        assert_eq!(patients.len(), 1);
        assert_eq!(patients[0].code_or_name, "Paciente Portable");

        let loaded_snap = vault_b.load_visit_snapshot(vid).unwrap();
        let stored_path = &loaded_snap.photos[&PhotoSlot::ExtraoralFrontalRest].path;
        assert_eq!(stored_path, &rel_photo);
        let resolved = resolve_vault_path(&dst_root, stored_path);
        let plain =
            read_patient_media_bytes(&resolved, Some(&crypto_b), Some(pid), "photos").unwrap();
        assert_eq!(plain, b"fake-jpg-bytes");

        let _ = std::fs::remove_dir_all(&src_root);
        let _ = std::fs::remove_dir_all(&dst_root);
        let _ = std::fs::remove_file(&bundle_path);
    }

    #[test]
    fn legacy_plaintext_triggers_warning_and_migrates_to_ciphertext_on_save() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("orthocraft_legacy_mig_{unique}"));
        let db_path = dir.join("vault.db");

        // 1. Create a pre-encryption plaintext vault
        let legacy_vault = PatientVault::open_file(&db_path).unwrap();
        let pid = legacy_vault
            .create_patient("Paciente Legacy", Some(31), "Nota en claro")
            .unwrap();
        let vid = legacy_vault
            .create_visit(
                pid,
                "Inicial",
                "2026-12-26",
                &VisitSnapshot {
                    bolton_u6: 45.2,
                    ..Default::default()
                },
            )
            .unwrap();
        drop(legacy_vault);

        // 2. Open with encryption enabled -> migrates legacy rows automatically
        let crypto = VaultCrypto::from_raw_key([0x99; 32]);
        let enc_vault = PatientVault::open_encrypted_file(&db_path, crypto.clone()).unwrap();

        // Raw SQLite cells MUST now be encrypted OCENC1 tokens
        let raw_name: String = enc_vault
            .conn
            .query_row(
                "SELECT code_or_name FROM patients WHERE id = ?1",
                params![pid],
                |r| r.get(0),
            )
            .unwrap();
        assert!(raw_name.starts_with("OCENC1:"));
        assert!(!raw_name.contains("Legacy"));

        let raw_snap: String = enc_vault
            .conn
            .query_row(
                "SELECT snapshot_json FROM visits WHERE id = ?1",
                params![vid],
                |r| r.get(0),
            )
            .unwrap();
        assert!(raw_snap.starts_with("OCENC1:"));

        // Direct compat read on a legacy plaintext string/file MUST flag was_legacy_plaintext = true
        let before_warns = crypto.legacy_plaintext_detected_count();
        let res = crypto
            .decrypt_string_with_status("texto plano legacy", b"test:field")
            .unwrap();
        assert!(res.was_legacy_plaintext);
        assert_eq!(res.data, "texto plano legacy");
        assert!(crypto.legacy_plaintext_detected_count() > before_warns);

        // Once re-encrypted, reading back has was_legacy_plaintext = false
        let re_enc = crypto.encrypt_string(&res.data, b"test:field").unwrap();
        let res2 = crypto
            .decrypt_string_with_status(&re_enc, b"test:field")
            .unwrap();
        assert!(!res2.was_legacy_plaintext);
        assert_eq!(res2.data, "texto plano legacy");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn patient_age_validation_bounds() {
        // Valid boundary values
        assert_eq!(validate_patient_age(""), Ok(None));
        assert_eq!(validate_patient_age("   "), Ok(None));
        assert_eq!(validate_patient_age("0"), Ok(Some(0)));
        assert_eq!(validate_patient_age("25"), Ok(Some(25)));
        assert_eq!(validate_patient_age("120"), Ok(Some(120)));

        // Out-of-range and invalid values
        assert!(validate_patient_age("-1").is_err());
        assert!(validate_patient_age("121").is_err());
        assert!(validate_patient_age("99999").is_err());
        assert!(validate_patient_age("abc").is_err());

        // Vault defense-in-depth rejection
        let vault = PatientVault::open_in_memory().unwrap();
        assert!(vault.create_patient("Valid Min", Some(0), "").is_ok());
        assert!(vault.create_patient("Valid Max", Some(120), "").is_ok());
        assert!(vault.create_patient("Invalid", Some(121), "").is_err());

        // DOB calculation & validation (leap years, future dates, boundaries)
        let today = (2026, 12, 27);
        assert_eq!(compute_age_from_dob(2026, 12, 27, today), Ok(0));
        assert_eq!(compute_age_from_dob(2012, 12, 27, today), Ok(14));
        assert_eq!(compute_age_from_dob(2012, 12, 28, today), Ok(13));
        assert_eq!(compute_age_from_dob(1906, 12, 27, today), Ok(120));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert!(compute_age_from_dob(2026, 12, 28, today).is_err()); // future
        assert!(compute_age_from_dob(1905, 12, 27, today).is_err()); // 121 years
        assert!(compute_age_from_dob(2026, 2, 29, today).is_err()); // invalid non-leap
        assert!(compute_age_from_dob(2026, 13, 1, today).is_err()); // invalid month
    }

    #[test]
    fn migrate_plaintext_rows_does_not_double_encrypt_existing_column() {
        let crypto = VaultCrypto::from_raw_key([0x33; 32]);
        let vault = PatientVault::open_in_memory_encrypted(crypto.clone()).unwrap();
        let enc_name = crypto
            .encrypt_string("Paciente Mixto", b"patient:name")
            .unwrap();
        vault
            .conn
            .execute(
                "INSERT INTO patients (code_or_name, age_years, notes) VALUES (?1, ?2, ?3)",
                params![enc_name, 22i64, "nota plana legacy"],
            )
            .unwrap();

        vault.migrate_plaintext_rows().unwrap();

        let patients = vault.list_patients().unwrap();
        assert_eq!(patients.len(), 1);
        assert_eq!(patients[0].code_or_name, "Paciente Mixto");
        assert_eq!(patients[0].notes, "nota plana legacy");
    }

    #[test]
    fn open_encrypted_file_rejects_wrong_key_immediately() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_path = std::env::temp_dir().join(format!("orthocraft_wrong_key_{unique}.db"));

        let key_a = VaultCrypto::from_raw_key([0x11; 32]);
        let key_b = VaultCrypto::from_raw_key([0x22; 32]);
        {
            let vault_a = PatientVault::open_encrypted_file(&db_path, key_a).unwrap();
            vault_a
                .create_patient("Secreto A", Some(18), "nota")
                .unwrap();
        }

        let res = PatientVault::open_encrypted_file(&db_path, key_b);
        assert!(matches!(res, Err(VaultError::DecryptionFailed)));

        let _ = std::fs::remove_file(&db_path);
    }
}
