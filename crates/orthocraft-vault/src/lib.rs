//! `orthocraft-vault` — Local-only, opt-in SQLite case & patient storage.
//!
//! Nothing is written to disk unless the clinician explicitly creates/saves a case.
//! Stores patients, clinical visits (Inicial / Control / Final), 3D/2D analysis snapshots,
//! and non-destructive clinical photography edits (8 standard orthodontic views).

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("Error de base de datos SQLite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("Error serializando datos del caso: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Error I/O creando carpeta del vault: {0}")]
    Io(#[from] std::io::Error),
}

/// Standard 8-view clinical orthodontic photography slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PhotoSlot {
    ExtraoralFrontalRest,
    ExtraoralFrontalSmile,
    ExtraoralProfile,
    IntraoralFrontal,
    IntraoralRightLateral,
    IntraoralLeftLateral,
    IntraoralUpperOcclusal,
    IntraoralLowerOcclusal,
}

pub const ALL_PHOTO_SLOTS: [PhotoSlot; 8] = [
    PhotoSlot::ExtraoralFrontalRest,
    PhotoSlot::ExtraoralFrontalSmile,
    PhotoSlot::ExtraoralProfile,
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
            Self::ExtraoralFrontalRest | Self::ExtraoralFrontalSmile | Self::ExtraoralProfile
        )
    }
}

/// Non-destructive clinical photo adjustments stored per photo slot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoEditRecord {
    pub path: String,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    /// Rotation in 90-degree increments (`0, 90, 180, 270`) + fine angle.
    pub rotate_90_steps: u8,
    pub brightness: f32,
    pub contrast: f32,
}

impl Default for PhotoEditRecord {
    fn default() -> Self {
        Self {
            path: String::new(),
            flip_horizontal: false,
            flip_vertical: false,
            rotate_90_steps: 0,
            brightness: 0.0,
            contrast: 1.0,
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
    pub photos: HashMap<PhotoSlot, PhotoEditRecord>,
}

/// Local SQLite patient & visit vault.
pub struct PatientVault {
    conn: Connection,
}

impl PatientVault {
    pub fn open_file(path: &Path) -> Result<Self, VaultError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let vault = Self { conn };
        vault.init_schema()?;
        Ok(vault)
    }

    pub fn open_in_memory() -> Result<Self, VaultError> {
        let conn = Connection::open_in_memory()?;
        let vault = Self { conn };
        vault.init_schema()?;
        Ok(vault)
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
        self.conn.execute(
            "INSERT INTO patients (code_or_name, age_years, notes) VALUES (?1, ?2, ?3)",
            params![code_or_name.trim(), age_years.map(|a| a as i64), notes.trim()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_patients(&self) -> Result<Vec<PatientRecord>, VaultError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, code_or_name, age_years, notes FROM patients ORDER BY id DESC")?;
        let rows = stmt.query_map([], |row| {
            let age: Option<i64> = row.get(2)?;
            Ok(PatientRecord {
                id: row.get(0)?,
                code_or_name: row.get(1)?,
                age_years: age.and_then(|a| u8::try_from(a).ok()),
                notes: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete_patient(&self, patient_id: i64) -> Result<(), VaultError> {
        self.conn
            .execute("DELETE FROM visits WHERE patient_id = ?1", params![patient_id])?;
        self.conn
            .execute("DELETE FROM patients WHERE id = ?1", params![patient_id])?;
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
        self.conn.execute(
            "INSERT INTO visits (patient_id, label, date_iso, snapshot_json) VALUES (?1, ?2, ?3, ?4)",
            params![patient_id, label.trim(), date_iso.trim(), json],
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
        self.conn.execute(
            "UPDATE visits SET snapshot_json = ?1 WHERE id = ?2",
            params![json, visit_id],
        )?;
        Ok(())
    }

    pub fn load_visit_snapshot(&self, visit_id: i64) -> Result<VisitSnapshot, VaultError> {
        let json: String = self.conn.query_row(
            "SELECT snapshot_json FROM visits WHERE id = ?1",
            params![visit_id],
            |row| row.get(0),
        )?;
        Ok(serde_json::from_str(&json)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_creates_patient_and_persists_visit_snapshot() {
        let vault = PatientVault::open_in_memory().expect("in-memory sqlite");
        let pid = vault.create_patient("Paciente Demo 01", Some(16), "Clase I").unwrap();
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

        let vid = vault.create_visit(pid, "Inicial", "2026-12-26", &snap).unwrap();
        let loaded = vault.load_visit_snapshot(vid).unwrap();
        assert!((loaded.bolton_u6 - 46.0).abs() < 1e-6);
        assert_eq!(loaded.ceph_landmarks.get("PT"), Some(&[245.0, 260.0]));
        assert!(loaded.photos[&PhotoSlot::IntraoralUpperOcclusal].flip_vertical);
    }
}
