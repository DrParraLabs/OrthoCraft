use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use orthocraft_ceph::{CephCalibration, landmark_from_code};
use orthocraft_core::ArchKind;
use orthocraft_ortho::{ArchDiscrepancyInput, BoltonInput, TransverseWidths};
use orthocraft_vault::{
    PatientVault, VaultCrypto, VaultError, VisitSnapshot, delete_patient_media,
    export_vault_bundle, import_vault_bundle, read_patient_media_bytes, resolve_vault_path,
    store_patient_media, store_patient_media_bytes_encrypted, to_vault_relative_path,
};

use crate::photos_ui::read_image_bytes_supporting_heic;

use super::AppState;

impl AppState {
    pub fn vault_root_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("OrthoCraft")
    }

    pub fn ensure_vault_open(&mut self) {
        if self.vault.is_some() {
            return;
        }
        let root = Self::vault_root_dir();
        let db_path = root.join("vault.db");
        self.vault_saved_in_keychain = VaultCrypto::is_keychain_opted_in(&root);
        match VaultCrypto::init_or_unlock_opt_in(&root) {
            Ok((crypto, recovery_key_opt)) => {
                match PatientVault::open_encrypted_file(&db_path, crypto) {
                    Ok(v) => {
                        self.vault = Some(v);
                        self.vault_needs_recovery_key = false;
                        self.vault_error_message = None;
                        if let Some(rk) = recovery_key_opt {
                            self.vault_recovery_key_created = Some(rk);
                        }
                        self.refresh_patients_list();
                    }
                    Err(e) => {
                        let msg = format!("No se pudo abrir vault cifrado: {e}");
                        self.vault_error_message = Some(msg.clone());
                        self.set_status_error(msg);
                    }
                }
            }
            Err(VaultError::RecoveryKeyRequired) => {
                self.vault_needs_recovery_key = true;
                self.vault_error_message = None;
                self.set_status_ok(
                    "Ingresa tu Clave de Recuperación para desbloquear la vault cifrada.",
                );
            }
            Err(e) => {
                let msg = format!("Error inicializando cifrado del vault: {e}");
                self.vault_error_message = Some(msg.clone());
                self.set_status_error(msg);
            }
        }
    }

    pub fn unlock_vault_with_recovery_key(&mut self) {
        let root = Self::vault_root_dir();
        let db_path = root.join("vault.db");
        let save_kc = self.vault_remember_in_keychain;
        match VaultCrypto::unlock_with_recovery_key_opt_in(
            &root,
            &self.vault_recovery_input,
            save_kc,
        ) {
            Ok(crypto) => match PatientVault::open_encrypted_file(&db_path, crypto) {
                Ok(v) => {
                    self.vault = Some(v);
                    self.vault_needs_recovery_key = false;
                    self.vault_error_message = None;
                    self.vault_saved_in_keychain = VaultCrypto::is_keychain_opted_in(&root);
                    self.vault_recovery_input.clear();
                    self.refresh_patients_list();
                    self.set_status_ok("Vault cifrada desbloqueada correctamente.");
                }
                Err(e) => {
                    let msg = match e {
                        VaultError::DecryptionFailed => {
                            "Clave de recuperación incorrecta. Revisa el formato e inténtalo de nuevo.".to_string()
                        }
                        other => format!("No se pudo abrir el vault: {other}"),
                    };
                    self.vault_error_message = Some(msg.clone());
                    self.set_status_error(msg);
                }
            },
            Err(_) => {
                let msg =
                    "Clave de recuperación incorrecta. Revisa el formato e inténtalo de nuevo."
                        .to_string();
                self.vault_error_message = Some(msg.clone());
                self.set_status_error(msg);
            }
        }
    }

    pub fn try_unlock_vault_with_keychain(&mut self) {
        let root = Self::vault_root_dir();
        let db_path = root.join("vault.db");
        match VaultCrypto::unlock_with_keychain_only(&root) {
            Ok(crypto) => match PatientVault::open_encrypted_file(&db_path, crypto) {
                Ok(v) => {
                    self.vault = Some(v);
                    self.vault_needs_recovery_key = false;
                    self.vault_error_message = None;
                    self.vault_saved_in_keychain = true;
                    let _ = std::fs::write(root.join("vault.keychain.enabled"), b"1");
                    self.refresh_patients_list();
                    self.set_status_ok("Vault desbloqueada con el Keychain del sistema.");
                }
                Err(e) => {
                    let msg = match e {
                        VaultError::DecryptionFailed => {
                            "No se pudo descifrar el vault con la clave del Keychain. Usa tu Clave de Recuperación.".to_string()
                        }
                        other => format!("No se pudo abrir el vault: {other}"),
                    };
                    self.vault_error_message = Some(msg.clone());
                    self.set_status_error(msg);
                }
            },
            Err(_) => {
                let msg =
                    "No se encontró la clave en el Keychain. Ingresa tu Clave de Recuperación."
                        .to_string();
                self.vault_error_message = Some(msg.clone());
                self.set_status_error(msg);
            }
        }
    }

    pub fn save_active_vault_key_to_keychain(&mut self) {
        let root = Self::vault_root_dir();
        if let Some(ref vault) = self.vault
            && let Some(c) = vault.crypto()
        {
            match c.save_to_keychain(&root) {
                Ok(()) => {
                    self.vault_saved_in_keychain = true;
                    self.status_message =
                        Some("Clave guardada en el Keychain para desbloqueo automático.".into());
                }
                Err(e) => {
                    self.status_message = Some(format!("No se pudo guardar en Keychain: {e}"));
                }
            }
        }
    }

    pub fn delete_patient_and_media(&mut self, pid: i64) {
        if let Some(ref vault) = self.vault
            && let Err(e) = vault.delete_patient(pid)
        {
            let msg = format!("No se pudo eliminar el paciente: {e}");
            self.vault_error_message = Some(msg.clone());
            self.set_status_error(msg);
            return;
        }
        delete_patient_media(&Self::vault_root_dir(), pid);
        if self.active_patient_id == Some(pid) {
            self.active_patient_id = None;
            self.active_visit_id = None;
            self.loaded_visit_id = None;
            self.visits_cache.clear();
            self.clear_workspace();
        }
        self.vault_error_message = None;
        self.refresh_patients_list();
    }

    pub fn export_vault_to_file(&mut self, dest: &Path) {
        if let Some(ref vault) = self.vault {
            let _ = vault.checkpoint();
        }
        let root = Self::vault_root_dir();
        match export_vault_bundle(&root, dest) {
            Ok(n) => {
                self.status_message = Some(format!(
                    "Vault cifrada exportada ({n} archivos) en {}.",
                    dest.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("archivo")
                ));
            }
            Err(e) => {
                self.status_message = Some(format!("Error exportando vault: {e}"));
            }
        }
    }

    pub fn import_vault_from_file(&mut self, src: &Path) {
        self.flush_pending_autosave();
        // Close active SQLite connection & clear in-memory patient selection before replacing files
        self.vault = None;
        self.active_patient_id = None;
        self.active_visit_id = None;
        self.loaded_visit_id = None;
        self.patients_cache.clear();
        self.visits_cache.clear();
        self.vault_recovery_key_created = None;
        self.vault_error_message = None;
        self.vault_needs_recovery_key = false;
        self.vault_saved_in_keychain = false;
        self.vault_recovery_input.clear();
        self.clear_workspace();

        let root = Self::vault_root_dir();
        match import_vault_bundle(src, &root) {
            Ok(n) => {
                self.ensure_vault_open();
                if self.vault_needs_recovery_key {
                    self.set_status_ok(format!(
                        "Vault importada ({n} archivos). Ingresa tu Clave de Recuperación para desbloquearla."
                    ));
                } else {
                    self.set_status_ok(format!(
                        "Vault cifrada importada y desbloqueada ({n} archivos)."
                    ));
                }
            }
            Err(e) => {
                self.ensure_vault_open();
                self.set_status_error(format!("Error importando vault: {e}"));
            }
        }
    }

    /// Archives any newly imported media files (STL, cephalogram, radiographs, clinical photos)
    /// into `OrthoCraft/patients/patient_<id>/` and updates in-memory paths without overwriting
    /// any existing SQLite visit snapshot. Returns `true` if any file path changed.
    pub fn archive_active_patient_media(&mut self) -> bool {
        let Some(pid) = self.active_patient_id else {
            return false;
        };
        let root = Self::vault_root_dir();
        let patient_dir = root.join("patients").join(format!("patient_{pid}"));
        let crypto = self.vault.as_ref().and_then(|v| v.crypto()).cloned();
        self.photos_ui.vault_crypto = crypto.clone();
        self.photos_ui.vault_patient_id = Some(pid);
        let mut changed = self.photos_ui.needs_vault_sync;
        self.photos_ui.needs_vault_sync = false;

        // 1. Archive Upper & Lower STLs (short-circuit in-memory check before any `exists()` stat syscall!)
        for arch_opt in [&mut self.upper, &mut self.lower] {
            if let Some(arch) = arch_opt.as_mut()
                && let Some(ref p_str) = arch.source_path
            {
                let src = Path::new(p_str);
                let needs_encrypt =
                    crypto.is_some() && src.extension().and_then(|e| e.to_str()) != Some("enc");
                if (!src.starts_with(&patient_dir) || needs_encrypt) && src.exists() {
                    if let Some(ref c) = crypto {
                        if let Ok(bytes) = std::fs::read(src)
                            && let Ok(dest) =
                                store_patient_media_bytes_encrypted(&root, c, pid, "stl", &bytes)
                        {
                            arch.source_path = Some(dest.display().to_string());
                            changed = true;
                        }
                    } else if let Ok(dest) = store_patient_media(&root, pid, "stl", src) {
                        arch.source_path = Some(dest.display().to_string());
                        changed = true;
                    }
                }
            }
        }

        // 2. Archive 2D Cephalometry radiograph (HEIC decoded before encrypting -> zero /tmp on restore!)
        if let Some(ref p_str) = self.ceph_ui.image_path {
            let src = Path::new(p_str);
            let needs_encrypt =
                crypto.is_some() && src.extension().and_then(|e| e.to_str()) != Some("enc");
            if (!src.starts_with(&patient_dir) || needs_encrypt) && src.exists() {
                if let Some(ref c) = crypto {
                    if let Ok(bytes) = read_image_bytes_supporting_heic(src)
                        && let Ok(dest) =
                            store_patient_media_bytes_encrypted(&root, c, pid, "ceph", &bytes)
                    {
                        self.ceph_ui.image_path = Some(dest.display().to_string());
                        changed = true;
                    }
                } else if let Ok(dest) = store_patient_media(&root, pid, "ceph", src) {
                    self.ceph_ui.image_path = Some(dest.display().to_string());
                    changed = true;
                }
            }
        }

        // 2b. Archive Panoramic & Frontal PA radiographs (encrypted into patients/patient_<id>/radiographs/)
        for rx_path_opt in [
            &mut self.radiographs_ui.panoramic.image_path,
            &mut self.radiographs_ui.frontal_pa.image_path,
        ] {
            if let Some(ref p_str) = *rx_path_opt {
                let src = Path::new(p_str);
                let needs_encrypt =
                    crypto.is_some() && src.extension().and_then(|e| e.to_str()) != Some("enc");
                if (!src.starts_with(&patient_dir) || needs_encrypt) && src.exists() {
                    if let Some(ref c) = crypto {
                        if let Ok(bytes) = read_image_bytes_supporting_heic(src)
                            && let Ok(dest) = store_patient_media_bytes_encrypted(
                                &root,
                                c,
                                pid,
                                "radiographs",
                                &bytes,
                            )
                        {
                            *rx_path_opt = Some(dest.display().to_string());
                            changed = true;
                        }
                    } else if let Ok(dest) = store_patient_media(&root, pid, "radiographs", src) {
                        *rx_path_opt = Some(dest.display().to_string());
                        changed = true;
                    }
                }
            }
        }

        // 3. Archive Clinical Photos (encrypted XChaCha20-Poly1305 blobs)
        for photo in self.photos_ui.photos.values_mut() {
            let src = Path::new(&photo.edit.path);
            let needs_encrypt =
                crypto.is_some() && src.extension().and_then(|e| e.to_str()) != Some("enc");
            if !photo.edit.path.is_empty()
                && (!src.starts_with(&patient_dir) || needs_encrypt)
                && src.exists()
            {
                if let Some(ref c) = crypto {
                    if let Ok(bytes) = read_image_bytes_supporting_heic(src)
                        && let Ok(dest) =
                            store_patient_media_bytes_encrypted(&root, c, pid, "photos", &bytes)
                    {
                        photo.edit.path = dest.display().to_string();
                        changed = true;
                    }
                } else if let Ok(dest) = store_patient_media(&root, pid, "photos", src) {
                    photo.edit.path = dest.display().to_string();
                    changed = true;
                }
            }
        }

        // 4. Archive entire imported folder pool (deduplicated by SHA-256 with the 9 slots)
        //    so the Mini-Visor (`⇄`) stays available after closing & reopening the patient!
        for thumb in &mut self.photos_ui.folder_thumbs {
            let src = thumb.path.as_path();
            let needs_encrypt =
                crypto.is_some() && src.extension().and_then(|e| e.to_str()) != Some("enc");
            if (!src.starts_with(&patient_dir) || needs_encrypt) && src.exists() {
                if let Some(ref c) = crypto {
                    if let Ok(bytes) = read_image_bytes_supporting_heic(src)
                        && let Ok(dest) =
                            store_patient_media_bytes_encrypted(&root, c, pid, "photos", &bytes)
                    {
                        thumb.path = dest;
                        changed = true;
                    }
                } else if let Ok(dest) = store_patient_media(&root, pid, "photos", src) {
                    thumb.path = dest;
                    changed = true;
                }
            }
        }

        changed
    }

    /// When a patient is active, ensures any newly imported STL, lateral cephalogram, or
    /// clinical photograph is copied into `OrthoCraft/patients/patient_<id>/` and auto-saved
    /// into the patient's active SQLite visit snapshot. In Quick Analysis (no active patient),
    /// does nothing (100% in-memory).
    /// Leaves any active patient case cleanly (flushing pending edits first) and clears the
    /// workspace for 100% in-memory Quick Analysis ("Análisis Rápido").
    pub fn enter_quick_analysis(&mut self) {
        self.flush_pending_autosave();
        self.active_patient_id = None;
        self.active_visit_id = None;
        self.loaded_visit_id = None;
        self.visits_cache.clear();
        self.clear_workspace();
    }

    fn snapshot_has_any_data(snap: &VisitSnapshot) -> bool {
        snap.upper_stl_path.is_some()
            || snap.lower_stl_path.is_some()
            || snap.ceph_image_path.is_some()
            || snap.panoramic_image_path.is_some()
            || snap.frontal_pa_image_path.is_some()
            || !snap.ceph_landmarks.is_empty()
            || snap.ceph_pixels_per_mm.is_some()
            || !snap.photos.is_empty()
            || !snap.photo_pool.is_empty()
            || snap.dicom_ref_path.is_some()
            || snap.upper_intercanine_mm.is_some()
            || snap.lower_intercanine_mm.is_some()
            || snap.upper_intermolar_mm.is_some()
            || snap.lower_intermolar_mm.is_some()
            || snap.upper_available_mm.abs() > 1e-6
            || snap.upper_required_mm.abs() > 1e-6
            || snap.lower_available_mm.abs() > 1e-6
            || snap.lower_required_mm.abs() > 1e-6
            || snap.bolton_u6.abs() > 1e-6
            || snap.bolton_l6.abs() > 1e-6
            || snap.bolton_u12.abs() > 1e-6
            || snap.bolton_l12.abs() > 1e-6
    }

    /// Immediately persists any unsaved edits for the currently loaded visit before switching
    /// patients, creating a blank visit, or entering comparison/preview modes.
    pub fn flush_pending_autosave(&mut self) {
        if self.icp_compare_active || self.viewing_prev_models_visit.is_some() {
            return;
        }
        let Some(pid) = self.active_patient_id else {
            return;
        };
        self.ensure_vault_open();
        if self.vault.is_none() || self.vault_needs_recovery_key {
            return;
        }
        let _ = self.archive_active_patient_media();
        let snap = self.build_visit_snapshot();
        let visit_is_loaded = self.loaded_visit_id.is_some();
        let safe_to_persist =
            visit_is_loaded || (Self::snapshot_has_any_data(&snap) && self.visits_cache.is_empty());
        if !safe_to_persist {
            return;
        }
        if let Ok(json) = serde_json::to_string(&snap) {
            let mut h = DefaultHasher::new();
            pid.hash(&mut h);
            self.loaded_visit_id.hash(&mut h);
            json.hash(&mut h);
            let sig = h.finish();
            if self.last_saved_snapshot_hash != Some(sig) {
                self.persist_active_patient_snapshot(pid, &snap);
            }
        }
    }

    pub fn sync_active_patient_media_and_autosave(&mut self) {
        if self.icp_compare_active || self.viewing_prev_models_visit.is_some() {
            return;
        }
        let Some(pid) = self.active_patient_id else {
            return;
        };
        self.ensure_vault_open();
        if self.vault.is_none() || self.vault_needs_recovery_key {
            return;
        }
        let changed = self.archive_active_patient_media();

        if changed {
            let visit_is_loaded = self.loaded_visit_id.is_some();
            let safe_to_persist = visit_is_loaded || self.visits_cache.is_empty();
            if safe_to_persist {
                let snap = self.build_visit_snapshot();
                self.persist_active_patient_snapshot(pid, &snap);
                self.refresh_patients_list();
                self.status_message =
                    Some("Archivos guardados en la ficha local del paciente.".into());
            }
            return;
        }

        // Periodically auto-save cephalometry landmarks/calibration, photo edits, and 3D metrics
        // ONLY when a visit is explicitly loaded (or when creating the very first visit
        // for a brand-new patient with data). Never overwrite an unloaded visit!
        if self.last_autosave_check.elapsed() >= Duration::from_millis(800) {
            self.last_autosave_check = Instant::now();
            let snap = self.build_visit_snapshot();
            if let Ok(json) = serde_json::to_string(&snap) {
                let mut h = DefaultHasher::new();
                pid.hash(&mut h);
                self.loaded_visit_id.hash(&mut h);
                json.hash(&mut h);
                let sig = h.finish();
                if self.last_saved_snapshot_hash != Some(sig) {
                    let visit_is_loaded = self.loaded_visit_id.is_some();
                    let safe_to_persist = visit_is_loaded
                        || (Self::snapshot_has_any_data(&snap) && self.visits_cache.is_empty());
                    if safe_to_persist {
                        self.persist_active_patient_snapshot(pid, &snap);
                    }
                }
            }
        }
    }

    fn persist_active_patient_snapshot(&mut self, pid: i64, snap: &VisitSnapshot) {
        let mut saved_ok = false;
        if let Some(vid) = self.loaded_visit_id {
            if let Some(ref vault) = self.vault {
                if let Err(e) = vault.save_visit_snapshot(vid, snap) {
                    self.set_status_error(format!("No se pudo guardar la visita: {e}"));
                } else {
                    self.active_visit_id = Some(vid);
                    saved_ok = true;
                }
            }
        } else if let Some(ref vault) = self.vault {
            // Never overwrite an unloaded existing visit! Only create a new visit.
            let label = if self.visits_cache.is_empty() {
                "Inicial".to_string()
            } else {
                format!("Visita {}", self.visits_cache.len() + 1)
            };
            let max_d =
                orthocraft_vault::days_in_month(self.new_visit_year, self.new_visit_month).max(1);
            let safe_day = self.new_visit_day.clamp(1, max_d);
            let date_iso = format!(
                "{:04}-{:02}-{:02}",
                self.new_visit_year, self.new_visit_month, safe_day
            );
            match vault.create_visit(pid, &label, &date_iso, snap) {
                Ok(vid) => {
                    self.active_visit_id = Some(vid);
                    self.loaded_visit_id = Some(vid);
                    self.refresh_patients_list();
                    saved_ok = true;
                }
                Err(e) => {
                    self.set_status_error(format!("No se pudo crear la visita: {e}"));
                }
            }
        }
        if saved_ok && let Ok(json) = serde_json::to_string(snap) {
            let mut h = DefaultHasher::new();
            pid.hash(&mut h);
            self.loaded_visit_id.hash(&mut h);
            json.hash(&mut h);
            self.last_saved_snapshot_hash = Some(h.finish());
        }
    }

    /// Resets all clinical data loaded in memory (3D models, measurements, ICP, simulation,
    /// bases, 2D cephalometry, radiographs, and clinical photos) so a newly created or selected
    /// patient/visit starts completely blank.
    pub fn clear_workspace(&mut self) {
        self.clear_arch(ArchKind::Upper);
        self.clear_arch(ArchKind::Lower);
        self.undo_3d_stack.clear();
        self.pending_point = None;
        self.measurements.clear();
        self.next_measurement_id = 1;
        self.transverse = TransverseWidths::default();
        self.upper_intercanine_link = None;
        self.lower_intercanine_link = None;
        self.upper_intermolar_link = None;
        self.lower_intermolar_link = None;
        self.upper_discrepancy = ArchDiscrepancyInput::default();
        self.lower_discrepancy = ArchDiscrepancyInput::default();
        self.upper_avail_link = None;
        self.lower_avail_link = None;
        self.bolton = BoltonInput::default();
        self.mixed_dentition = orthocraft_ortho::MixedDentitionInput::default();
        self.bolton_est_notes.clear();
        self.occlusogram_enabled = false;
        self.occlusogram_stats_upper = None;
        self.occlusogram_stats_lower = None;
        self.manual_crown_pending = None;
        self.manual_crowns.clear();
        self.dragging_crown_pt = None;
        self.arch_curve_pts_upper.clear();
        self.arch_curve_pts_lower.clear();
        self.dragging_arch_pt = None;
        self.icp_compare_active = false;
        self.viewing_prev_models_visit = None;
        self.pre_preview_ortho_backup = None;
        self.pending_sim_after_seg = None;
        self.icp_ref_visit_id = None;
        self.icp_mov_visit_id = None;
        let (today_y, today_m, today_d) = orthocraft_vault::today_ymd();
        self.new_visit_year = today_y;
        self.new_visit_month = today_m;
        self.new_visit_day = today_d;
        self.icp_pairs_moving.clear();
        self.icp_pairs_fixed.clear();
        self.icp_last_result = None;
        self.heatmap_enabled = false;
        self.last_vertex_distances = None;
        self.sim_upper = None;
        self.sim_lower = None;
        self.sim_variants_upper.clear();
        self.sim_variants_lower.clear();
        self.active_sim_variant_upper = None;
        self.active_sim_variant_lower = None;
        self.sim_progress = 0.0;
        self.sim_playing = false;
        self.base_report_upper = None;
        self.base_report_lower = None;
        self.arch_load_error_upper = None;
        self.arch_load_error_lower = None;
        self.models_stl_auto_collapsed = false;
        self.presentation_mode = false;
        self.last_saved_snapshot_hash = None;
        self.ceph_ui.clear_case();
        self.dicom_ui.clear_case();
        self.radiographs_ui.clear_case();
        self.photos_ui.clear_case();
    }

    /// Loads only the saved 3D STL models from a previous visit snapshot (leaving current
    /// photos/radiographs untouched). Useful when starting a new blank record and wanting to
    /// inspect models from an earlier date.
    pub fn load_visit_models_only(&mut self, visit_id: i64) {
        if self.loaded_visit_id == Some(visit_id) && self.viewing_prev_models_visit.is_some() {
            self.exit_prev_models_preview();
            return;
        }
        if self.viewing_prev_models_visit.is_none() && !self.icp_compare_active {
            self.flush_pending_autosave();
            self.pre_preview_ortho_backup = Some(super::Ortho3DBackup {
                transverse: self.transverse.clone(),
                upper_discrepancy: self.upper_discrepancy,
                lower_discrepancy: self.lower_discrepancy,
                bolton: self.bolton,
                manual_crowns: self.manual_crowns.clone(),
            });
        }
        let Some(ref vault) = self.vault else {
            return;
        };
        let visit_meta = self
            .visits_cache
            .iter()
            .find(|v| v.id == visit_id)
            .map(|v| (v.label.clone(), v.date_iso.clone()));
        match vault.load_visit_snapshot(visit_id) {
            Ok(snap) => {
                // Pause autosave if viewing models from a different visit than the loaded one,
                // so autosave never overwrites the active visit's STLs with historical models!
                self.viewing_prev_models_visit = if self.loaded_visit_id == Some(visit_id) {
                    None
                } else {
                    Some(visit_id)
                };
                self.icp_compare_active = false;
                let root = Self::vault_root_dir();
                let mut loaded_any = false;
                if let Some(ref p) = snap.upper_stl_path {
                    let resolved = resolve_vault_path(&root, p);
                    if resolved.exists() {
                        self.load_arch_from_path(ArchKind::Upper, &resolved);
                        loaded_any = true;
                    } else {
                        self.clear_arch(ArchKind::Upper);
                    }
                } else {
                    self.clear_arch(ArchKind::Upper);
                }
                if let Some(ref p) = snap.lower_stl_path {
                    let resolved = resolve_vault_path(&root, p);
                    if resolved.exists() {
                        self.load_arch_from_path(ArchKind::Lower, &resolved);
                        loaded_any = true;
                    } else {
                        self.clear_arch(ArchKind::Lower);
                    }
                } else {
                    self.clear_arch(ArchKind::Lower);
                }
                let label_txt = visit_meta
                    .map(|(l, d)| format!("'{l}' ({d})"))
                    .unwrap_or_else(|| format!("#{visit_id}"));
                if loaded_any {
                    self.set_status_ok(format!("Modelos 3D cargados desde visita {label_txt}."));
                } else {
                    self.set_status_ok(format!(
                        "La visita {label_txt} no tiene modelos STL guardados."
                    ));
                }
            }
            Err(e) => {
                self.set_status_error(format!("No se pudieron cargar los modelos previos: {e}"));
            }
        }
    }

    /// Exits read-only preview of historical STLs, restoring only the active visit's 3D arches
    /// and the backed-up 3D orthodontic metrics (without touching 2D Ceph, Radiographs, or Photos).
    pub fn exit_prev_models_preview(&mut self) {
        self.viewing_prev_models_visit = None;
        let root = Self::vault_root_dir();
        if let Some(vid) = self.loaded_visit_id
            && let Some(snap) = self
                .vault
                .as_ref()
                .and_then(|v| v.load_visit_snapshot(vid).ok())
        {
            if let Some(ref p) = snap.upper_stl_path {
                let resolved = resolve_vault_path(&root, p);
                if resolved.exists() {
                    self.load_arch_from_path(ArchKind::Upper, &resolved);
                } else {
                    self.clear_arch(ArchKind::Upper);
                }
            } else {
                self.clear_arch(ArchKind::Upper);
            }
            if let Some(ref p) = snap.lower_stl_path {
                let resolved = resolve_vault_path(&root, p);
                if resolved.exists() {
                    self.load_arch_from_path(ArchKind::Lower, &resolved);
                } else {
                    self.clear_arch(ArchKind::Lower);
                }
            } else {
                self.clear_arch(ArchKind::Lower);
            }
        } else {
            self.clear_arch(ArchKind::Upper);
            self.clear_arch(ArchKind::Lower);
        }
        if let Some(backup) = self.pre_preview_ortho_backup.take() {
            self.transverse = backup.transverse;
            self.upper_discrepancy = backup.upper_discrepancy;
            self.lower_discrepancy = backup.lower_discrepancy;
            self.bolton = backup.bolton;
            self.manual_crowns = backup.manual_crowns;
        }
        self.set_status_ok("Vista previa cerrada; modelos actuales restaurados.");
    }

    pub fn refresh_patients_list(&mut self) {
        let Some(ref vault) = self.vault else {
            return;
        };
        let list_res = vault.list_patients();
        let visits_res = self.active_patient_id.map(|pid| vault.list_visits(pid));
        match list_res {
            Ok(list) => {
                self.patients_cache = list;
            }
            Err(e) => {
                let msg = format!("No se pudo leer la lista de pacientes: {e}");
                self.vault_error_message = Some(msg.clone());
                self.set_status_error(msg);
            }
        }
        if let Some(Ok(vlist)) = visits_res {
            self.visits_cache = vlist;
        }
    }

    pub fn build_visit_snapshot(&self) -> VisitSnapshot {
        let root = Self::vault_root_dir();
        let mut ceph_landmarks = HashMap::new();
        for (id, pt) in &self.ceph_ui.points {
            ceph_landmarks.insert(id.info().code.to_string(), *pt);
        }
        let mut photos = self.photos_ui.export_records();
        for edit in photos.values_mut() {
            if !edit.path.is_empty() {
                edit.path = to_vault_relative_path(&root, Path::new(&edit.path));
            }
        }
        VisitSnapshot {
            upper_stl_path: self
                .upper
                .as_ref()
                .and_then(|a| a.source_path.as_deref())
                .map(|p| to_vault_relative_path(&root, Path::new(p))),
            lower_stl_path: self
                .lower
                .as_ref()
                .and_then(|a| a.source_path.as_deref())
                .map(|p| to_vault_relative_path(&root, Path::new(p))),
            upper_intercanine_mm: self.transverse.upper_intercanine_mm,
            lower_intercanine_mm: self.transverse.lower_intercanine_mm,
            upper_intermolar_mm: self.transverse.upper_intermolar_mm,
            lower_intermolar_mm: self.transverse.lower_intermolar_mm,
            upper_available_mm: self.upper_discrepancy.available_space_mm,
            upper_required_mm: self.upper_discrepancy.required_space_mm,
            lower_available_mm: self.lower_discrepancy.available_space_mm,
            lower_required_mm: self.lower_discrepancy.required_space_mm,
            bolton_u6: self.bolton.upper_anterior_6_mm,
            bolton_l6: self.bolton.lower_anterior_6_mm,
            bolton_u12: self.bolton.upper_overall_12_mm,
            bolton_l12: self.bolton.lower_overall_12_mm,
            ceph_image_path: self
                .ceph_ui
                .image_path
                .as_deref()
                .map(|p| to_vault_relative_path(&root, Path::new(p))),
            ceph_pixels_per_mm: self.ceph_ui.calibration.map(|c| c.pixels_per_mm),
            ceph_landmarks,
            panoramic_image_path: self
                .radiographs_ui
                .panoramic
                .image_path
                .as_deref()
                .map(|p| to_vault_relative_path(&root, Path::new(p))),
            frontal_pa_image_path: self
                .radiographs_ui
                .frontal_pa
                .image_path
                .as_deref()
                .map(|p| to_vault_relative_path(&root, Path::new(p))),
            photos,
            photo_pool: self
                .photos_ui
                .folder_thumbs
                .iter()
                .map(|t| to_vault_relative_path(&root, &t.path))
                .collect(),
            dicom_ref_path: self.dicom_ui.linked_dicom_ref.clone(),
        }
    }

    pub fn restore_visit_snapshot(&mut self, ctx: &eframe::egui::Context, snap: VisitSnapshot) {
        let root = Self::vault_root_dir();
        self.icp_compare_active = false;
        self.viewing_prev_models_visit = None;
        self.pre_preview_ortho_backup = None;
        self.pending_sim_after_seg = None;
        self.undo_3d_stack.clear();
        self.next_measurement_id = 1;
        self.upper_intercanine_link = None;
        self.lower_intercanine_link = None;
        self.upper_intermolar_link = None;
        self.lower_intermolar_link = None;
        self.upper_avail_link = None;
        self.lower_avail_link = None;
        self.base_report_upper = None;
        self.base_report_lower = None;
        self.manual_crown_pending = None;
        self.manual_crowns.clear();
        self.bolton_est_notes.clear();
        self.dragging_crown_pt = None;
        self.arch_curve_pts_upper.clear();
        self.arch_curve_pts_lower.clear();
        self.dragging_arch_pt = None;
        self.measurements.clear();
        self.pending_point = None;
        self.icp_ref_visit_id = None;
        self.icp_mov_visit_id = None;
        let (today_y, today_m, today_d) = orthocraft_vault::today_ymd();
        self.new_visit_year = today_y;
        self.new_visit_month = today_m;
        self.new_visit_day = today_d;
        self.icp_pairs_moving.clear();
        self.icp_pairs_fixed.clear();
        self.icp_last_result = None;
        self.heatmap_enabled = false;
        self.last_vertex_distances = None;
        self.sim_upper = None;
        self.sim_lower = None;
        self.sim_variants_upper.clear();
        self.sim_variants_lower.clear();
        self.active_sim_variant_upper = None;
        self.active_sim_variant_lower = None;
        self.sim_progress = 0.0;
        self.sim_playing = false;
        self.arch_load_error_upper = None;
        self.arch_load_error_lower = None;
        self.models_stl_auto_collapsed = false;
        self.ceph_ui.clear_case();
        self.dicom_ui.clear_case();
        self.radiographs_ui.clear_case();
        self.photos_ui.clear_case();

        if let Some(ref p) = snap.upper_stl_path {
            let resolved = resolve_vault_path(&root, p);
            if resolved.exists() {
                self.load_arch_from_path(ArchKind::Upper, &resolved);
            } else {
                self.clear_arch(ArchKind::Upper);
            }
        } else {
            self.clear_arch(ArchKind::Upper);
        }
        if let Some(ref p) = snap.lower_stl_path {
            let resolved = resolve_vault_path(&root, p);
            if resolved.exists() {
                self.load_arch_from_path(ArchKind::Lower, &resolved);
            } else {
                self.clear_arch(ArchKind::Lower);
            }
        } else {
            self.clear_arch(ArchKind::Lower);
        }

        self.transverse.upper_intercanine_mm = snap.upper_intercanine_mm;
        self.transverse.lower_intercanine_mm = snap.lower_intercanine_mm;
        self.transverse.upper_intermolar_mm = snap.upper_intermolar_mm;
        self.transverse.lower_intermolar_mm = snap.lower_intermolar_mm;
        self.upper_discrepancy.available_space_mm = snap.upper_available_mm;
        self.upper_discrepancy.required_space_mm = snap.upper_required_mm;
        self.lower_discrepancy.available_space_mm = snap.lower_available_mm;
        self.lower_discrepancy.required_space_mm = snap.lower_required_mm;
        self.bolton.upper_anterior_6_mm = snap.bolton_u6;
        self.bolton.lower_anterior_6_mm = snap.bolton_l6;
        self.bolton.upper_overall_12_mm = snap.bolton_u12;
        self.bolton.lower_overall_12_mm = snap.bolton_l12;

        let crypto = self.vault.as_ref().and_then(|v| v.crypto()).cloned();
        self.ceph_ui.clear_image();
        if let Some(ref p) = snap.ceph_image_path {
            let resolved = resolve_vault_path(&root, p);
            if resolved.exists()
                && let Ok(bytes) = read_patient_media_bytes(
                    &resolved,
                    crypto.as_ref(),
                    self.active_patient_id,
                    "ceph",
                )
            {
                let resolved_str = resolved.display().to_string();
                if resolved.extension().and_then(|e| e.to_str()) == Some("enc") {
                    self.ceph_ui
                        .load_image_from_bytes(ctx, &resolved_str, bytes);
                } else {
                    self.ceph_ui.load_image_from_path(ctx, &resolved);
                }
            }
        }
        self.ceph_ui.calibration = snap.ceph_pixels_per_mm.map(|px| CephCalibration {
            pixels_per_mm: px,
            reference_mm: 10.0,
        });
        self.ceph_ui.points.clear();
        for (code, pt) in snap.ceph_landmarks {
            if let Some(id) = landmark_from_code(&code) {
                self.ceph_ui.points.insert(id, pt);
            }
        }

        // Restore Panoramic & Frontal PA radiographs directly into RAM
        self.radiographs_ui.panoramic.clear();
        self.radiographs_ui.pano_detections.clear();
        if let Some(ref p) = snap.panoramic_image_path {
            let resolved = resolve_vault_path(&root, p);
            if resolved.exists()
                && let Ok(bytes) = read_patient_media_bytes(
                    &resolved,
                    crypto.as_ref(),
                    self.active_patient_id,
                    "radiographs",
                )
            {
                let _ = self.radiographs_ui.panoramic.load_from_bytes(
                    ctx,
                    "rx_panoramic",
                    &resolved.display().to_string(),
                    &bytes,
                );
            }
        }
        self.radiographs_ui.frontal_pa.clear();
        if let Some(ref p) = snap.frontal_pa_image_path {
            let resolved = resolve_vault_path(&root, p);
            if resolved.exists()
                && let Ok(bytes) = read_patient_media_bytes(
                    &resolved,
                    crypto.as_ref(),
                    self.active_patient_id,
                    "radiographs",
                )
            {
                let _ = self.radiographs_ui.frontal_pa.load_from_bytes(
                    ctx,
                    "rx_frontal_pa",
                    &resolved.display().to_string(),
                    &bytes,
                );
            }
        }

        self.photos_ui.vault_crypto = crypto.clone();
        self.photos_ui.vault_patient_id = self.active_patient_id;
        self.photos_ui.photos.clear();
        for (slot, mut edit) in snap.photos {
            let resolved = resolve_vault_path(&root, &edit.path);
            if resolved.exists() {
                edit.path = resolved.display().to_string();
                if resolved.extension().and_then(|e| e.to_str()) == Some("enc") {
                    if let Ok(bytes) = read_patient_media_bytes(
                        &resolved,
                        crypto.as_ref(),
                        self.active_patient_id,
                        "photos",
                    ) {
                        self.photos_ui.load_photo_from_bytes_into_slot(
                            ctx,
                            slot,
                            &edit.path,
                            &bytes,
                            Some(edit.clone()),
                        );
                    }
                } else {
                    self.photos_ui
                        .load_photo_into_slot(ctx, slot, &resolved, Some(edit.clone()));
                }
            }
        }
        let pool_paths: Vec<PathBuf> = snap
            .photo_pool
            .iter()
            .map(|p| resolve_vault_path(&root, p))
            .filter(|p| p.exists())
            .collect();
        self.photos_ui
            .start_load_folder_gallery_from_paths(ctx, pool_paths);
        self.dicom_ui
            .restore_external_ref(snap.dicom_ref_path.as_deref());
        self.loaded_visit_id = self.active_visit_id;
        if let Some(pid) = self.active_patient_id
            && let Ok(json) = serde_json::to_string(&self.build_visit_snapshot())
        {
            let mut h = DefaultHasher::new();
            pid.hash(&mut h);
            self.active_visit_id.hash(&mut h);
            json.hash(&mut h);
            self.last_saved_snapshot_hash = Some(h.finish());
        }
        self.status_message = Some("Visita clínica restaurada desde el vault local.".into());
    }
}
