use eframe::egui::{self, Align, Layout, RichText, Ui, Vec2};

use crate::state::WorkspaceMode;
use crate::theme::{ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, TEXT_MUTED};

use super::{OrthoCraftApp, card_frame};

impl OrthoCraftApp {
    pub(super) fn draw_patients_window(&mut self, ctx: &egui::Context) {
        let mut open = self.state.show_patients_window;
        let mut close_window = false;
        let mut load_visit_id: Option<i64> = None;

        egui::Window::new("Registro local de Pacientes (Vault Cifrada · Opt-in)")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_size(Vec2::new(740.0, 450.0))
            .min_size(Vec2::new(680.0, 380.0))
            .show(ctx, |ui| {
                let mut export_bundle_dest: Option<std::path::PathBuf> = None;
                let mut import_bundle_src: Option<std::path::PathBuf> = None;
                ui.horizontal(|ui| {
                    if let Some(ref vault) = self.state.vault
                        && let Some(c) = vault.crypto()
                    {
                        ui.label(
                            RichText::new(format!(
                                "Cifrado local activo (XChaCha20-Poly1305 · ID {})",
                                c.fingerprint()
                            ))
                            .size(11.0)
                            .color(ACCENT_EMERALD),
                        );
                    } else if self.state.vault_needs_recovery_key {
                        ui.label(
                            RichText::new("Vault cifrada bloqueada — ingresa tu Clave de Recuperación")
                                .size(11.0)
                                .color(ACCENT_AMBER),
                        );
                    } else {
                        ui.label(
                            RichText::new(
                                "Base de datos 100% local (nunca sube datos a la nube). Sin paciente seleccionado (Análisis Rápido), todo queda en memoria.",
                            )
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("Importar…")
                            .on_hover_text("Importa una copia cifrada .orthovault desde otro equipo")
                            .clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .add_filter("OrthoCraft Vault", &["orthovault"])
                                .pick_file()
                        {
                            import_bundle_src = Some(path);
                        }
                        if self.state.vault.is_some()
                            && ui
                                .small_button("Exportar (.orthovault)")
                                .on_hover_text(
                                    "Exporta tu vault cifrada en un solo archivo portable (macOS / Windows / Linux)",
                                )
                                .clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_file_name("OrthoCraft-Backup.orthovault")
                                .add_filter("OrthoCraft Vault", &["orthovault"])
                                .save_file()
                        {
                            export_bundle_dest = Some(path);
                        }
                    });
                });
                if let Some(dest) = export_bundle_dest {
                    self.state.export_vault_to_file(&dest);
                }
                if let Some(src) = import_bundle_src {
                    self.state.import_vault_from_file(&src);
                }

                if let Some(ref vault) = self.state.vault
                    && let Some(c) = vault.crypto()
                    && c.legacy_plaintext_detected_count() > 0
                {
                    ui.label(
                        RichText::new(format!(
                            "Aviso: se detectaron {} archivo(s)/registro(s) legacy sin cifrar; se re-cifran automáticamente al guardar.",
                            c.legacy_plaintext_detected_count()
                        ))
                        .size(10.5)
                        .color(ACCENT_AMBER),
                    );
                }

                if let Some(rk) = self.state.vault_recovery_key_created.clone() {
                    ui.add_space(4.0);
                    card_frame(ui, |ui| {
                        ui.label(
                            RichText::new("Guarda tu Clave de Recuperación (se muestra una sola vez):")
                                .strong()
                                .size(11.5)
                                .color(ACCENT_AMBER),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&rk)
                                    .monospace()
                                    .strong()
                                    .size(12.5)
                                    .color(crate::theme::palette(ui.ctx()).text_strong),
                            );
                            if ui.small_button("Copiar").clicked() {
                                ui.ctx().copy_text(rk.clone());
                                self.state.status_message = Some("Clave de Recuperación copiada al portapapeles.".into());
                            }
                            if !self.state.vault_saved_in_keychain
                                && ui
                                    .small_button("Guardar en Keychain")
                                    .on_hover_text(
                                        "Opcional: guarda la clave en el Keychain del sistema para desbloqueo automático",
                                    )
                                    .clicked()
                            {
                                self.state.save_active_vault_key_to_keychain();
                            }
                            if ui.small_button("Ya la guardé").clicked() {
                                self.state.vault_recovery_key_created = None;
                            }
                        });
                        ui.label(
                            RichText::new(if self.state.vault_saved_in_keychain {
                                "✓ Guardada en el Keychain de este equipo. Usa la Clave de Recuperación si abres tu vault en otro computador."
                            } else {
                                "¿Quieres guardar la clave en el Keychain para no ingresarla cada vez? Si prefieres, puedes desbloquear siempre con tu Clave de Recuperación."
                            })
                                .size(10.5)
                                .color(if self.state.vault_saved_in_keychain { ACCENT_EMERALD } else { TEXT_MUTED }),
                        );
                    });
                }

                if self.state.vault_needs_recovery_key {
                    ui.add_space(6.0);
                    card_frame(ui, |ui| {
                        let mut submit = false;
                        ui.horizontal(|ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.state.vault_recovery_input)
                                    .hint_text("OC-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX")
                                    .desired_width(300.0),
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit = true;
                            }
                            if ui.button("Desbloquear Vault").clicked() {
                                submit = true;
                            }
                            if ui
                                .small_button("Usar Keychain")
                                .on_hover_text("Desbloquea usando la clave ya guardada en el Keychain del sistema")
                                .clicked()
                            {
                                self.state.try_unlock_vault_with_keychain();
                            }
                        });
                        if submit {
                            self.state.unlock_vault_with_recovery_key();
                        }
                        if let Some(ref err) = self.state.vault_error_message {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(err)
                                    .strong()
                                    .size(11.5)
                                    .color(ACCENT_ROSE),
                            );
                        }
                        ui.checkbox(
                            &mut self.state.vault_remember_in_keychain,
                            "Guardar clave en el Keychain del sistema para desbloqueo automático",
                        );
                    });
                    return;
                }
                if let Some(ref err) = self.state.vault_error_message {
                    ui.label(RichText::new(err).strong().size(11.5).color(ACCENT_ROSE));
                }
                ui.separator();

                ui.columns(2, |cols| {
                    // Left column: Patients
                    cols[0].label(RichText::new("Pacientes").strong().size(13.0));
                    card_frame(&mut cols[0], |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.state.new_patient_name)
                                    .hint_text("Nombre o código…")
                                    .desired_width(165.0),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.state.new_patient_age)
                                    .hint_text("Edad")
                                    .desired_width(60.0),
                            );
                            if ui.button("Crear").clicked() && !self.state.new_patient_name.trim().is_empty() {
                                match orthocraft_vault::validate_patient_age(&self.state.new_patient_age) {
                                    Ok(age) => {
                                        self.state.patient_form_error = None;
                                        let name = self.state.new_patient_name.clone();
                                        let notes = self.state.new_patient_notes.clone();
                                        if let Some(ref vault) = self.state.vault {
                                            match vault.create_patient(&name, age, &notes) {
                                                Ok(pid) => {
                                                    self.state.flush_pending_autosave();
                                                    self.state.clear_workspace();
                                                    self.state.active_patient_id = Some(pid);
                                                    self.state.active_visit_id = None;
                                                    self.state.loaded_visit_id = None;
                                                    self.state.visits_cache.clear();
                                                    self.state.new_patient_name.clear();
                                                    self.state.new_patient_age.clear();
                                                    self.state.new_patient_dob_year = None;
                                                    self.state.new_patient_dob_month = None;
                                                    self.state.new_patient_dob_day = None;
                                                    self.state.new_patient_notes.clear();
                                                    self.state.refresh_patients_list();
                                                    self.state.set_status_ok(format!(
                                                        "Paciente '{name}' creado (ficha en blanco)."
                                                    ));
                                                }
                                                Err(e) => {
                                                    let msg = format!("No se pudo crear el paciente: {e}");
                                                    self.state.patient_form_error = Some(msg.clone());
                                                    self.state.set_status_error(msg);
                                                }
                                            }
                                        }
                                    }
                                    Err(msg) => {
                                        self.state.patient_form_error = Some(msg.clone());
                                        self.state.set_status_error(msg);
                                    }
                                }
                            }
                        });
                        // Date of birth selector (auto-calculates validated age 0..=120)
                        let today = orthocraft_vault::today_ymd();
                        let mut dob_changed = false;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("F. nac.:").size(11.0).color(TEXT_MUTED));
                            let max_days = match (
                                self.state.new_patient_dob_year,
                                self.state.new_patient_dob_month,
                            ) {
                                (Some(y), Some(m)) => orthocraft_vault::days_in_month(y, m).max(1),
                                (_, Some(m)) => orthocraft_vault::days_in_month(2024, m).max(1),
                                _ => 31,
                            };
                            if let Some(d) = self.state.new_patient_dob_day
                                && d > max_days
                            {
                                self.state.new_patient_dob_day = Some(max_days);
                            }
                            let day_lbl = self
                                .state
                                .new_patient_dob_day
                                .map_or_else(|| "Día".to_string(), |d| format!("{d:02}"));
                            egui::ComboBox::from_id_salt("patient_dob_day")
                                .selected_text(day_lbl)
                                .width(52.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_value(&mut self.state.new_patient_dob_day, None, "—")
                                        .clicked()
                                    {
                                        dob_changed = true;
                                    }
                                    for d in 1..=max_days {
                                        if ui
                                            .selectable_value(
                                                &mut self.state.new_patient_dob_day,
                                                Some(d),
                                                format!("{d:02}"),
                                            )
                                            .clicked()
                                        {
                                            dob_changed = true;
                                        }
                                    }
                                });
                            let month_lbl = self
                                .state
                                .new_patient_dob_month
                                .map_or_else(|| "Mes".to_string(), |m| format!("{m:02}"));
                            egui::ComboBox::from_id_salt("patient_dob_month")
                                .selected_text(month_lbl)
                                .width(54.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_value(&mut self.state.new_patient_dob_month, None, "—")
                                        .clicked()
                                    {
                                        dob_changed = true;
                                    }
                                    for m in 1..=12u8 {
                                        if ui
                                            .selectable_value(
                                                &mut self.state.new_patient_dob_month,
                                                Some(m),
                                                format!("{m:02}"),
                                            )
                                            .clicked()
                                        {
                                            dob_changed = true;
                                        }
                                    }
                                });
                            let year_lbl = self
                                .state
                                .new_patient_dob_year
                                .map_or_else(|| "Año".to_string(), |y| y.to_string());
                            egui::ComboBox::from_id_salt("patient_dob_year")
                                .selected_text(year_lbl)
                                .width(64.0)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_value(&mut self.state.new_patient_dob_year, None, "—")
                                        .clicked()
                                    {
                                        dob_changed = true;
                                    }
                                    for y in ((today.0 - 120)..=today.0).rev() {
                                        if ui
                                            .selectable_value(
                                                &mut self.state.new_patient_dob_year,
                                                Some(y),
                                                y.to_string(),
                                            )
                                            .clicked()
                                        {
                                            dob_changed = true;
                                        }
                                    }
                                });
                            if (self.state.new_patient_dob_day.is_some()
                                || self.state.new_patient_dob_month.is_some()
                                || self.state.new_patient_dob_year.is_some())
                                && ui
                                    .small_button("✕")
                                    .on_hover_text("Limpiar fecha de nacimiento")
                                    .clicked()
                            {
                                self.state.new_patient_dob_day = None;
                                self.state.new_patient_dob_month = None;
                                self.state.new_patient_dob_year = None;
                                self.state.patient_form_error = None;
                            }
                        });
                        if dob_changed
                            && let (Some(y), Some(m), Some(d)) = (
                                self.state.new_patient_dob_year,
                                self.state.new_patient_dob_month,
                                self.state.new_patient_dob_day,
                            )
                        {
                            match orthocraft_vault::compute_age_from_dob(y, m, d, today) {
                                Ok(age) => {
                                    self.state.new_patient_age = age.to_string();
                                    self.state.patient_form_error = None;
                                }
                                Err(msg) => {
                                    self.state.new_patient_age.clear();
                                    self.state.patient_form_error = Some(msg);
                                }
                            }
                        }
                        if let Some(ref err) = self.state.patient_form_error {
                            ui.label(RichText::new(err).strong().size(11.0).color(ACCENT_ROSE));
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut self.state.new_patient_notes)
                                .hint_text("Notas breves (opcional)")
                                .desired_width(f32::INFINITY),
                        );
                    });

                    cols[0].add_space(6.0);
                    let mut select_pid: Option<i64> = None;
                    let mut delete_pid: Option<i64> = None;
                    egui::ScrollArea::vertical().id_salt("patients_scroll").show(&mut cols[0], |ui| {
                        for p in &self.state.patients_cache {
                            let selected = self.state.active_patient_id == Some(p.id);
                            ui.horizontal(|ui| {
                                let age_txt = p.age_years.map_or(String::new(), |a| format!(" ({a} a.)"));
                                if ui
                                    .selectable_label(selected, format!("{}{age_txt}", p.code_or_name))
                                    .clicked()
                                {
                                    select_pid = Some(p.id);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("✕").on_hover_text("Eliminar paciente").clicked() {
                                        delete_pid = Some(p.id);
                                    }
                                });
                            });
                        }
                    });

                    if let Some(pid) = select_pid
                        && self.state.active_patient_id != Some(pid)
                    {
                        self.state.flush_pending_autosave();
                        self.state.clear_workspace();
                        self.state.active_patient_id = Some(pid);
                        self.state.active_visit_id = None;
                        self.state.loaded_visit_id = None;
                        self.state.visits_cache.clear();
                        self.state.refresh_patients_list();
                    }
                    if let Some(pid) = delete_pid {
                        self.state.delete_patient_and_media(pid);
                    }

                    // Right column: Visits for selected patient
                    cols[1].horizontal(|ui| {
                        ui.label(RichText::new("Visitas / Etapas").strong().size(13.0));
                        if self.state.active_patient_id.is_some() {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Trabajar con paciente →").clicked() {
                                    // Always restore the selected (or latest) visit if it isn't loaded yet!
                                    let target_vid = self
                                        .state
                                        .active_visit_id
                                        .or_else(|| self.state.visits_cache.first().map(|v| v.id));
                                    if let Some(vid) = target_vid
                                        && self.state.loaded_visit_id != Some(vid)
                                    {
                                        load_visit_id = Some(vid);
                                    } else {
                                        self.state.show_welcome = false;
                                        close_window = true;
                                    }
                                }
                            });
                        }
                    });
                    if let Some(pid) = self.state.active_patient_id {
                        card_frame(&mut cols[1], |ui| {
                            let today_v = orthocraft_vault::today_ymd();
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.state.new_visit_label)
                                        .hint_text("Ej. Inicial / Control 6m")
                                        .desired_width(135.0),
                                );
                                if ui
                                    .button("Nueva en blanco")
                                    .on_hover_text(
                                        "Crea un nuevo registro vacío para esta fecha y limpia la vista actual",
                                    )
                                    .clicked()
                                {
                                    self.state.flush_pending_autosave();
                                    let label = if self.state.new_visit_label.trim().is_empty() {
                                        "Visita"
                                    } else {
                                        self.state.new_visit_label.trim()
                                    }
                                    .to_string();
                                    let max_d = orthocraft_vault::days_in_month(
                                        self.state.new_visit_year,
                                        self.state.new_visit_month,
                                    )
                                    .max(1);
                                    let safe_day = self.state.new_visit_day.clamp(1, max_d);
                                    let date_iso = format!(
                                        "{:04}-{:02}-{:02}",
                                        self.state.new_visit_year,
                                        self.state.new_visit_month,
                                        safe_day
                                    );
                                    let empty_snap = orthocraft_vault::VisitSnapshot::default();
                                    if let Some(ref vault) = self.state.vault {
                                        match vault.create_visit(pid, &label, &date_iso, &empty_snap) {
                                            Ok(vid) => {
                                                self.state.clear_workspace();
                                                self.state.active_visit_id = Some(vid);
                                                self.state.loaded_visit_id = Some(vid);
                                                self.state.vault_error_message = None;
                                                self.state.set_status_ok(format!(
                                                    "Nuevo registro '{label}' ({date_iso}) creado en blanco."
                                                ));
                                                self.state.refresh_patients_list();
                                            }
                                            Err(e) => {
                                                let msg = format!("No se pudo crear la visita: {e}");
                                                self.state.vault_error_message = Some(msg.clone());
                                                self.state.set_status_error(msg);
                                            }
                                        }
                                    }
                                }
                                if ui
                                    .add_enabled(
                                        !self.state.icp_compare_active
                                            && self.state.viewing_prev_models_visit.is_none(),
                                        egui::Button::new("Guardar actual").small(),
                                    )
                                    .on_hover_text(
                                        if self.state.icp_compare_active
                                            || self.state.viewing_prev_models_visit.is_some()
                                        {
                                            "Sal del modo comparación o vista previa antes de guardar una visita"
                                        } else {
                                            "Guarda los modelos, radiografías y fotos actuales como una nueva visita"
                                        },
                                    )
                                    .clicked()
                                {
                                    self.state.ensure_vault_open();
                                    self.state.archive_active_patient_media();
                                    let snap = self.state.build_visit_snapshot();
                                    let label = if self.state.new_visit_label.trim().is_empty() {
                                        "Visita"
                                    } else {
                                        self.state.new_visit_label.trim()
                                    };
                                    let max_d = orthocraft_vault::days_in_month(
                                        self.state.new_visit_year,
                                        self.state.new_visit_month,
                                    )
                                    .max(1);
                                    let safe_day = self.state.new_visit_day.clamp(1, max_d);
                                    let date_iso = format!(
                                        "{:04}-{:02}-{:02}",
                                        self.state.new_visit_year,
                                        self.state.new_visit_month,
                                        safe_day
                                    );
                                    if let Some(ref vault) = self.state.vault {
                                        match vault.create_visit(pid, label, &date_iso, &snap) {
                                            Ok(vid) => {
                                                self.state.active_visit_id = Some(vid);
                                                self.state.loaded_visit_id = Some(vid);
                                                self.state.viewing_prev_models_visit = None;
                                                self.state.pre_preview_ortho_backup = None;
                                                self.state.vault_error_message = None;
                                                self.state.set_status_ok(format!(
                                                    "Visita '{label}' ({date_iso}) guardada localmente."
                                                ));
                                                self.state.refresh_patients_list();
                                            }
                                            Err(e) => {
                                                let msg = format!("No se pudo guardar la visita: {e}");
                                                self.state.vault_error_message = Some(msg.clone());
                                                self.state.set_status_error(msg);
                                            }
                                        }
                                    }
                                }
                            });
                            // Visit date selector (Día / Mes / Año) saved as YYYY-MM-DD for progress simulation
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Fecha:").size(11.0).color(TEXT_MUTED));
                                let max_days = orthocraft_vault::days_in_month(
                                    self.state.new_visit_year,
                                    self.state.new_visit_month,
                                )
                                .max(1);
                                if self.state.new_visit_day > max_days {
                                    self.state.new_visit_day = max_days;
                                }
                                egui::ComboBox::from_id_salt("visit_date_day")
                                    .selected_text(format!("{:02}", self.state.new_visit_day))
                                    .width(48.0)
                                    .show_ui(ui, |ui| {
                                        for d in 1..=max_days {
                                            ui.selectable_value(
                                                &mut self.state.new_visit_day,
                                                d,
                                                format!("{d:02}"),
                                            );
                                        }
                                    });
                                egui::ComboBox::from_id_salt("visit_date_month")
                                    .selected_text(format!("{:02}", self.state.new_visit_month))
                                    .width(48.0)
                                    .show_ui(ui, |ui| {
                                        for m in 1..=12u8 {
                                            ui.selectable_value(
                                                &mut self.state.new_visit_month,
                                                m,
                                                format!("{m:02}"),
                                            );
                                        }
                                    });
                                egui::ComboBox::from_id_salt("visit_date_year")
                                    .selected_text(self.state.new_visit_year.to_string())
                                    .width(62.0)
                                    .show_ui(ui, |ui| {
                                        for y in (1990..=(today_v.0 + 1)).rev() {
                                            ui.selectable_value(
                                                &mut self.state.new_visit_year,
                                                y,
                                                y.to_string(),
                                            );
                                        }
                                    });
                                if ui
                                    .small_button("Hoy")
                                    .on_hover_text("Establecer la fecha de hoy")
                                    .clicked()
                                {
                                    self.state.new_visit_year = today_v.0;
                                    self.state.new_visit_month = today_v.1;
                                    self.state.new_visit_day = today_v.2;
                                }
                            });
                            if let Some(vid) = self.state.active_visit_id
                                && self.state.loaded_visit_id == Some(vid)
                                && !self.state.icp_compare_active
                                && self.state.viewing_prev_models_visit.is_none()
                                && ui.small_button("Sobrescribir visita activa con estado actual").clicked()
                            {
                                self.state.ensure_vault_open();
                                self.state.archive_active_patient_media();
                                let snap = self.state.build_visit_snapshot();
                                if let Some(ref vault) = self.state.vault {
                                    match vault.save_visit_snapshot(vid, &snap) {
                                        Ok(()) => {
                                            self.state.vault_error_message = None;
                                            self.state.last_saved_snapshot_hash = None;
                                            self.state.set_status_ok("Visita activa actualizada.");
                                        }
                                        Err(e) => {
                                            let msg = format!("No se pudo actualizar la visita: {e}");
                                            self.state.vault_error_message = Some(msg.clone());
                                            self.state.set_status_error(msg);
                                        }
                                    }
                                }
                            }
                        });

                        cols[1].add_space(6.0);
                        egui::ScrollArea::vertical().id_salt("visits_scroll").show(&mut cols[1], |ui| {
                            for v in &self.state.visits_cache {
                                let is_active = self.state.loaded_visit_id == Some(v.id);
                                ui.horizontal(|ui| {
                                    if ui
                                        .selectable_label(is_active, format!("{} · {}", v.label, v.date_iso))
                                        .clicked()
                                    {
                                        load_visit_id = Some(v.id);
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("Cargar").clicked() {
                                            load_visit_id = Some(v.id);
                                        }
                                    });
                                });
                            }
                        });
                    } else {
                        cols[1].label(
                            RichText::new("Selecciona o crea un paciente a la izquierda para guardar/cargar sus visitas (STL + Cefalometría + 8 Fotos).")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    }
                });
            });

        if let Some(vid) = load_visit_id {
            self.state.flush_pending_autosave();
            if let Some(ref vault) = self.state.vault {
                match vault.load_visit_snapshot(vid) {
                    Ok(snap) => {
                        self.state.active_visit_id = Some(vid);
                        self.state.vault_error_message = None;
                        self.state.restore_visit_snapshot(ctx, snap);
                        self.state.show_welcome = false;
                        open = false;
                    }
                    Err(e) => {
                        let msg = format!("No se pudo cargar la visita: {e}");
                        self.state.vault_error_message = Some(msg.clone());
                        self.state.set_status_error(msg);
                    }
                }
            }
        }
        if close_window {
            open = false;
        }
        self.state.show_patients_window = open;
    }

    pub(super) fn draw_model_setup_window(&mut self, ctx: &egui::Context) {
        let mut open = self.state.show_model_setup;
        egui::Window::new("Configuración — Clínica y Modelos IA locales")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(480.0, 560.0))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(500.0)
                    .show(ui, |ui| {
                // 0. Clinic / Doctor Letterhead for PDF / Markdown reports
                card_frame(ui, |ui| {
                    ui.label(
                        RichText::new("Membrete Clínico (Informes PDF / Markdown)")
                            .strong()
                            .size(12.5),
                    );
                    ui.add_space(3.0);
                    let mut prefs_changed = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Clínica:").size(11.0).color(TEXT_MUTED));
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.state.clinic_name)
                                    .hint_text("Nombre de clínica o consulta…")
                                    .desired_width(340.0),
                            )
                            .changed()
                        {
                            prefs_changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Doctor(a):").size(11.0).color(TEXT_MUTED));
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.state.doctor_name)
                                    .hint_text("Dr./Dra. Nombre Apellido")
                                    .desired_width(332.0),
                            )
                            .changed()
                        {
                            prefs_changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Logo PDF:").size(11.0).color(TEXT_MUTED));
                        if ui.small_button("Seleccionar PNG/JPG…").clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title("Seleccionar logo clínico (PNG / JPG)")
                                .add_filter("Imagen", &["png", "PNG", "jpg", "JPG", "jpeg", "JPEG"])
                                .pick_file()
                        {
                            self.state.clinic_logo_path = path.display().to_string();
                            self.state.clinic_logo_cache = None;
                            prefs_changed = true;
                        }
                        if !self.state.clinic_logo_path.trim().is_empty() {
                            let fname = std::path::Path::new(&self.state.clinic_logo_path)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("logo");
                            ui.label(RichText::new(fname).size(10.5).color(ACCENT_TEAL));
                            if ui
                                .small_button(RichText::new("Quitar").color(TEXT_MUTED))
                                .clicked()
                            {
                                self.state.clinic_logo_path.clear();
                                self.state.clinic_logo_cache = None;
                                prefs_changed = true;
                            }
                        } else {
                            ui.label(RichText::new("Sin logo").size(10.5).color(TEXT_MUTED));
                        }
                    });
                    if prefs_changed {
                        self.state.save_user_preferences();
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Tema visual:").size(11.0).color(TEXT_MUTED));
                        let prev_theme = self.state.clinical_theme;
                        for th in crate::theme::ClinicalTheme::ALL {
                            ui.selectable_value(&mut self.state.clinical_theme, th, th.label());
                        }
                        if self.state.clinical_theme != prev_theme {
                            self.state.save_user_preferences();
                        }
                    });
                });

                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "OrthoCraft corre 100% local en tu equipo (nunca se suben imágenes ni STL a la nube). Los modelos IA son opcionales y se guardan en tu carpeta local de aplicación.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
                ui.add_space(8.0);

                // 1. CEPHA29 (2D Cephalometry)
                let cepha_ready = !self.state.ceph_ui.onnx_model_path.trim().is_empty()
                    && std::path::Path::new(self.state.ceph_ui.onnx_model_path.trim()).exists();
                let cepha_dl = self.state.ceph_ui.download_rx.is_some();
                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("1. Cefalometría 2D — CEPHA29 (~28 MB)").strong().size(12.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if cepha_ready {
                                if ui.small_button("Cambiar…").clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("ONNX", &["onnx"])
                                        .pick_file()
                                {
                                    self.state.ceph_ui.onnx_model_path = path.display().to_string();
                                    self.state.save_user_preferences();
                                }
                                ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                            } else if ui
                                .add_enabled(!cepha_dl, egui::Button::new(if cepha_dl { "Descargando…" } else { "Descargar" }))
                                .clicked()
                            {
                                self.state.ceph_ui.start_cepha29_download(ctx);
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Auto-trazado de 29 puntos (HRNet-W32) · Autor: MuhammadNabeelSh / Aariz (CC-BY-4.0)")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(6.0);

                // 2. iMeshSegNet (3D Crown Segmentation)
                let imesh_ready = !self.state.seg_onnx_path.trim().is_empty()
                    && std::path::Path::new(self.state.seg_onnx_path.trim()).exists();
                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("2. Coronas 3D — iMeshSegNet 17 clases (ONNX)").strong().size(12.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if imesh_ready {
                                if ui.small_button("Cambiar…").clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("ONNX", &["onnx"])
                                        .pick_file()
                                {
                                    self.state.seg_onnx_path = path.display().to_string();
                                    self.state.save_user_preferences();
                                }
                                ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                            } else if ui.button("Seleccionar .onnx…").clicked()
                                && let Some(path) = rfd::FileDialog::new()
                                    .add_filter("ONNX", &["onnx"])
                                    .pick_file()
                            {
                                self.state.seg_onnx_path = path.display().to_string();
                                self.state.save_user_preferences();
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Segmentación FDI de coronas STL · Tai-Hsien/MeshSegNet (MIT) · Exportable con scripts/export_imeshsegnet_onnx.py")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });

                // 3. Clinical Photos AI (YuNet + CLIP ViT-B/32, behind `--features photo-ai`)
                #[cfg(feature = "photo-ai")]
                {
                    ui.add_space(6.0);
                    let photos_ready = self.state.photos_ui.are_ai_models_ready();
                    let photos_dl = self.state.photos_ui.model_dl_rx.is_some();
                    card_frame(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("3. Fotografías Clínicas — YuNet + CLIP (~85 MB)").strong().size(12.5));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if photos_ready {
                                    ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                                } else if ui
                                    .add_enabled(!photos_dl, egui::Button::new(if photos_dl { "Descargando…" } else { "Descargar" }))
                                    .clicked()
                                {
                                    self.state.photos_ui.start_photo_models_download(ctx);
                                }
                            });
                        });
                        ui.label(
                            RichText::new("Selección de 9 vistas, nivelación de ojos y recorte · OpenCV YuNet + OpenAI CLIP (MIT)")
                                .size(10.5)
                                .color(TEXT_MUTED),
                        );
                    });
                }

                // 4. Panoramic Dental Screening (liodon-ai/dental-panoramic-detector, CC-BY-NC-4.0)
                ui.add_space(6.0);
                let pano_ready = self.state.radiographs_ui.is_pano_ai_ready();
                let pano_dl = self.state.radiographs_ui.pano_model_dl_rx.is_some();
                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("4. Panorámica — Detector IA (~10.6 MB)").strong().size(12.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pano_ready {
                                ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                            } else if ui
                                .add_enabled(!pano_dl, egui::Button::new(if pano_dl { "Descargando…" } else { "Descargar" }))
                                .clicked()
                            {
                                self.state.radiographs_ui.start_pano_model_download(ctx);
                            }
                        });
                    });
                    ui.label(
                        RichText::new("Screening de caries, lesión periapical e impactados · liodon-ai (CC-BY-NC-4.0)")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(6.0);

                // 5. Atlas 3D Raíces (University of Dundee CC-BY)
                let tpl_dir = crate::state::AppState::default_templates_dir();
                let tpl_count = orthocraft_core::count_installed_templates(&tpl_dir);
                let tpl_ready = tpl_count == 14;
                let tpl_dl = self.state.templates_dl_rx.is_some();
                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("5. Atlas 3D Raíces — University of Dundee (CC BY)")
                                .strong()
                                .size(12.5),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if tpl_ready {
                                ui.label(RichText::new("✓ Instalado").strong().color(ACCENT_EMERALD));
                            } else if ui
                                .add_enabled(
                                    !tpl_dl,
                                    egui::Button::new(if tpl_dl { "Descargando…" } else { "Descargar" }),
                                )
                                .clicked()
                            {
                                self.state.start_templates_download(ctx);
                            }
                        });
                    });
                    ui.label(
                        RichText::new("14 moldes corona+raíz permanentes para ajuste ICP 3D y raíces translúcidas en el simulador")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });

                #[cfg(feature = "photo-ai")]
                {
                    ui.add_space(6.0);
                    let modnet_ready = self.state.photos_ui.is_modnet_ready();
                    let modnet_dl = self.state.photos_ui.modnet_dl_rx.is_some();
                    card_frame(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("6. Fondo Clínico Retrato — Xenova/modnet (~6.6 MB)")
                                    .strong()
                                    .size(12.5),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if modnet_ready {
                                    ui.label(
                                        RichText::new("✓ Instalado")
                                            .strong()
                                            .color(ACCENT_EMERALD),
                                    );
                                } else if ui
                                    .add_enabled(
                                        !modnet_dl,
                                        egui::Button::new(if modnet_dl {
                                            "Descargando…"
                                        } else {
                                            "Descargar"
                                        }),
                                    )
                                    .clicked()
                                {
                                    self.state.photos_ui.start_modnet_download(ctx);
                                }
                            });
                        });
                        ui.label(
                            RichText::new(
                                "Estandariza el fondo de fotos extraorales (blanco clínico, gris neutro o estudio oscuro) · Apache-2.0",
                            )
                            .size(10.5)
                            .color(TEXT_MUTED),
                        );
                    });
                }

                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Continuar a OrthoCraft").clicked() {
                            self.state.show_model_setup = false;
                        }
                    });
                });
            });
        self.state.show_model_setup = open;
    }

    pub(super) fn draw_welcome_screen(&mut self, ui: &mut Ui) {
        if self.state.logo_texture.is_none()
            && let Ok(img) = image::load_from_memory(include_bytes!(
                "../../../../assets/icons/icon-rounded-512.png"
            ))
        {
            let rgba = img
                .resize_exact(128, 128, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let color_img = egui::ColorImage::from_rgba_unmultiplied([128, 128], rgba.as_raw());
            self.state.logo_texture = Some(ui.ctx().load_texture(
                "orthocraft_welcome_logo",
                color_img,
                egui::TextureOptions::LINEAR,
            ));
        }

        let pal = crate::theme::palette(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        let center = rect.center();
        let card_w = 640.0;
        let card_h = 430.0;

        // Top-right dedicated actions bar on the welcome splash (Update, Config, Theme)
        egui::Area::new(egui::Id::unique("welcome_topbar_area"))
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-18.0, 14.0))
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    let upd_label = if self.state.updater.has_update() {
                        RichText::new("● Actualizar")
                            .strong()
                            .color(pal.accent_emerald)
                    } else {
                        RichText::new("Actualizar")
                    };
                    if ui
                        .button(upd_label)
                        .on_hover_text("Buscar y aplicar actualizaciones desde GitHub (1 clic)")
                        .clicked()
                    {
                        self.state.updater.show_window = true;
                        if self.state.updater.latest.is_none() {
                            self.state.updater.start_check();
                        }
                    }
                    if ui
                        .button("Configuración")
                        .on_hover_text("Configurar clínica, tema, modelos IA locales y atlas 3D")
                        .clicked()
                    {
                        self.state.show_model_setup = true;
                    }
                    let theme_lbl = match self.state.clinical_theme {
                        crate::theme::ClinicalTheme::LightClinic => "🌙 Oscuro",
                        crate::theme::ClinicalTheme::DarkRadiology => "☀ Claro",
                    };
                    if ui
                        .button(theme_lbl)
                        .on_hover_text("Cambiar entre tema Claro (Consulta) y Oscuro (Radiología)")
                        .clicked()
                    {
                        self.state.clinical_theme = match self.state.clinical_theme {
                            crate::theme::ClinicalTheme::LightClinic => {
                                crate::theme::ClinicalTheme::DarkRadiology
                            }
                            crate::theme::ClinicalTheme::DarkRadiology => {
                                crate::theme::ClinicalTheme::LightClinic
                            }
                        };
                        self.state.save_user_preferences();
                    }
                });
            });

        egui::Area::new(egui::Id::unique("welcome_screen_area"))
            .fixed_pos(center - Vec2::new(card_w * 0.5, card_h * 0.5))
            .show(ui.ctx(), |ui| {
                ui.set_width(card_w);
                ui.vertical_centered(|ui| {
                    if let Some(ref tex) = self.state.logo_texture {
                        ui.add(egui::Image::new((tex.id(), Vec2::splat(74.0))));
                        ui.add_space(8.0);
                    }
                    ui.label(
                        RichText::new("OrthoCraft")
                            .strong()
                            .size(28.0)
                            .color(pal.text_strong),
                    );
                    ui.add_space(4.0);
                    egui::Frame::NONE
                        .fill(pal.accent_emerald.gamma_multiply(0.14))
                        .corner_radius(egui::CornerRadius::same(14))
                        .inner_margin(egui::Margin::symmetric(12, 4))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("Ortodoncia Digital · 100% Local y Privado")
                                    .strong()
                                    .size(11.5)
                                    .color(pal.accent_emerald),
                            );
                        });
                });

                ui.add_space(22.0);

                ui.columns(2, |cols| {
                    // Option 1: Ver Pacientes (Encrypted Vault)
                    card_frame(&mut cols[0], |ui| {
                        ui.set_min_height(178.0);
                        ui.label(
                            RichText::new("Pacientes")
                                .strong()
                                .size(17.0)
                                .color(pal.text_strong),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "Abre tu vault local cifrada (XChaCha20-Poly1305) para gestionar fichas, visitas e historial de STL, radiografías y fotografías.",
                            )
                            .size(12.2)
                            .color(pal.text_muted),
                        );
                        ui.add_space(26.0);
                        if ui
                            .add_sized(
                                [ui.available_width(), 38.0],
                                egui::Button::new(
                                    RichText::new("Abrir Pacientes")
                                        .strong()
                                        .size(13.0)
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(pal.accent_teal)
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(egui::CornerRadius::same(19)),
                            )
                            .clicked()
                        {
                            self.state.ensure_vault_open();
                            self.state.show_patients_window = true;
                        }
                    });

                    // Option 2: Análisis Rápido (In-memory 2×2 launchpad)
                    card_frame(&mut cols[1], |ui| {
                        ui.set_min_height(178.0);
                        ui.label(
                            RichText::new("Análisis Rápido")
                                .strong()
                                .size(17.0)
                                .color(pal.text_strong),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("En memoria, sin guardar datos en disco.")
                                .size(11.8)
                                .color(pal.text_muted),
                        );
                        ui.add_space(10.0);

                        let tile_btn = |ui: &mut Ui, title: &str, sub: &str| -> bool {
                            let w = ui.available_width();
                            let (rect, resp) = ui.allocate_exact_size(
                                Vec2::new(w, 52.0),
                                egui::Sense::click(),
                            );
                            let fill = if resp.hovered() {
                                pal.accent_tonal
                            } else {
                                pal.bg_subtle
                            };
                            let stroke = if resp.hovered() {
                                egui::Stroke::new(1.0, pal.accent_teal)
                            } else {
                                egui::Stroke::new(1.0, pal.border_subtle)
                            };
                            let p = ui.painter_at(rect);
                            p.rect_filled(rect, egui::CornerRadius::same(10), fill);
                            p.rect_stroke(
                                rect,
                                egui::CornerRadius::same(10),
                                stroke,
                                egui::StrokeKind::Inside,
                            );
                            p.text(
                                rect.left_top() + Vec2::new(10.0, 10.0),
                                egui::Align2::LEFT_TOP,
                                title,
                                egui::FontId::proportional(12.2),
                                if resp.hovered() {
                                    pal.accent_teal
                                } else {
                                    pal.text_strong
                                },
                            );
                            p.text(
                                rect.left_bottom() + Vec2::new(10.0, -9.0),
                                egui::Align2::LEFT_BOTTOM,
                                sub,
                                egui::FontId::proportional(10.0),
                                pal.text_muted,
                            );
                            resp.clicked()
                        };

                        ui.columns(2, |g| {
                            if tile_btn(&mut g[0], "Fotografías", "9 vistas · IA") {
                                self.state.enter_quick_analysis();
                                self.state.workspace_mode = WorkspaceMode::ClinicalPhotos;
                                self.state.show_welcome = false;
                            }
                            if tile_btn(&mut g[1], "Radiografías", "OPG · Cefalo 2D") {
                                self.state.enter_quick_analysis();
                                self.state.workspace_mode = WorkspaceMode::Cephalometry2D;
                                self.state.show_welcome = false;
                            }
                        });
                        ui.add_space(6.0);
                        ui.columns(2, |g| {
                            if tile_btn(&mut g[0], "Modelos 3D", "STL · Bolton · Sim.") {
                                self.state.enter_quick_analysis();
                                self.state.workspace_mode = WorkspaceMode::Models3D;
                                self.state.show_welcome = false;
                            }
                            if tile_btn(&mut g[1], "CBCT / DICOM", "MPR · 3D GPU") {
                                self.state.enter_quick_analysis();
                                self.state.workspace_mode = WorkspaceMode::DicomCbct;
                                self.state.show_welcome = false;
                            }
                        });
                    });
                });

                ui.add_space(14.0);

                // AI Models status bar
                let cepha_ok = !self.state.ceph_ui.onnx_model_path.trim().is_empty()
                    && std::path::Path::new(self.state.ceph_ui.onnx_model_path.trim()).exists();
                let imesh_ok = !self.state.seg_onnx_path.trim().is_empty()
                    && std::path::Path::new(self.state.seg_onnx_path.trim()).exists();

                card_frame(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Modelos IA locales:")
                                .size(11.5)
                                .color(pal.text_muted),
                        );
                        ui.label(
                            RichText::new(if cepha_ok {
                                "CEPHA29 ✓"
                            } else {
                                "CEPHA29 (pendiente)"
                            })
                            .size(11.5)
                            .color(if cepha_ok {
                                pal.accent_emerald
                            } else {
                                pal.accent_amber
                            }),
                        );
                        ui.label(RichText::new("·").color(pal.text_muted));
                        ui.label(
                            RichText::new(if imesh_ok {
                                "iMeshSegNet ✓"
                            } else {
                                "iMeshSegNet (opcional)"
                            })
                            .size(11.5)
                            .color(if imesh_ok {
                                pal.accent_emerald
                            } else {
                                pal.text_muted
                            }),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                    .size(11.0)
                                    .color(pal.text_muted),
                            );
                        });
                    });
                });

                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(
                            "Uso educativo y de investigación (PolyForm Noncommercial) · No es un dispositivo médico certificado.",
                        )
                        .size(10.5)
                        .color(pal.text_muted),
                    );
                });
            });
    }
}
