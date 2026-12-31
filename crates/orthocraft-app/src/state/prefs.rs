use std::path::PathBuf;

use orthocraft_ceph::{CephPanel, CustomCephDef, CustomMetricKind, LandmarkId, landmark_from_code};
use orthocraft_core::{ArchForm, BaseStyle, IntermolarCriterion};
use serde_json::{Value, json};

use super::AppState;

/// User-selectable policy when calculating Bolton 6/12 or Arch Discrepancy with missing FDI teeth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MissingToothPolicy {
    /// Strict textbook mode: do not compute ratio/discrepancy until all required teeth are measured.
    #[default]
    BlockUntilComplete,
    /// Pragmatic mode: estimate missing teeth from the contralateral homologue (or scaled reference).
    EstimateContralateral,
}

impl MissingToothPolicy {
    pub const ALL: [Self; 2] = [Self::BlockUntilComplete, Self::EstimateContralateral];

    pub fn label(self) -> &'static str {
        match self {
            Self::BlockUntilComplete => "Bloquear hasta completar",
            Self::EstimateContralateral => "Estimar con homólogo contralateral",
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::BlockUntilComplete => "block_until_complete",
            Self::EstimateContralateral => "estimate_contralateral",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "estimate_contralateral" => Self::EstimateContralateral,
            _ => Self::BlockUntilComplete,
        }
    }
}

fn arch_form_to_id(form: ArchForm) -> &'static str {
    match form {
        ArchForm::Ovoid => "ovoid",
        ArchForm::Square => "square",
        ArchForm::Tapered => "tapered",
    }
}

fn arch_form_from_id(id: &str) -> ArchForm {
    match id {
        "square" => ArchForm::Square,
        "tapered" => ArchForm::Tapered,
        _ => ArchForm::Ovoid,
    }
}

fn base_style_to_id(style: BaseStyle) -> &'static str {
    match style {
        BaseStyle::Horseshoe => "horseshoe",
        BaseStyle::Study => "study",
    }
}

fn base_style_from_id(id: &str) -> BaseStyle {
    match id {
        "study" => BaseStyle::Study,
        _ => BaseStyle::Horseshoe,
    }
}

#[derive(Debug, Clone, PartialEq)]
struct UserPreferences {
    intermolar_criterion: IntermolarCriterion,
    missing_tooth_policy: MissingToothPolicy,
    auto_segment_on_load: bool,
    show_analysis_overlay: bool,
    sim_arch_form: ArchForm,
    sim_show_ideal_curve: bool,
    sim_show_vertical_axes: bool,
    sim_show_3d_roots: bool,
    sim_natural_color: bool,
    base_style: BaseStyle,
    base_height_mm: f64,
    base_hollow: bool,
    base_wall_mm: f64,
    seg_onnx_path: String,
    ceph_onnx_path: String,
    dicom_root_dir: Option<String>,
    clinic_name: String,
    doctor_name: String,
    clinic_logo_path: String,
    clinical_theme: crate::theme::ClinicalTheme,
    custom_ceph_defs: Vec<CustomCephDef>,
    ceph_export_panels: Vec<(CephPanel, bool)>,
    ceph_export_include_profilogram: bool,
    ceph_export_include_custom: bool,
}

impl UserPreferences {
    fn from_state(state: &AppState) -> Self {
        Self {
            intermolar_criterion: state.intermolar_criterion,
            missing_tooth_policy: state.missing_tooth_policy,
            auto_segment_on_load: state.auto_segment_on_load,
            show_analysis_overlay: state.show_analysis_overlay,
            sim_arch_form: state.sim_arch_form,
            sim_show_ideal_curve: state.sim_show_ideal_curve,
            sim_show_vertical_axes: state.sim_show_vertical_axes,
            sim_show_3d_roots: state.sim_show_3d_roots,
            sim_natural_color: state.sim_natural_color,
            base_style: state.base_style,
            base_height_mm: state.base_height_mm,
            base_hollow: state.base_hollow,
            base_wall_mm: state.base_wall_mm,
            seg_onnx_path: state.seg_onnx_path.clone(),
            ceph_onnx_path: state.ceph_ui.onnx_model_path.clone(),
            dicom_root_dir: state.dicom_ui.dicom_root_dir.clone(),
            clinic_name: state.clinic_name.clone(),
            doctor_name: state.doctor_name.clone(),
            clinic_logo_path: state.clinic_logo_path.clone(),
            clinical_theme: state.clinical_theme,
            custom_ceph_defs: state.ceph_ui.custom_defs.clone(),
            ceph_export_panels: state.ceph_ui.export_panels.clone(),
            ceph_export_include_profilogram: state.ceph_ui.export_include_profilogram,
            ceph_export_include_custom: state.ceph_ui.export_include_custom,
        }
    }

    fn apply_to_state(&self, state: &mut AppState) {
        state.intermolar_criterion = self.intermolar_criterion;
        state.missing_tooth_policy = self.missing_tooth_policy;
        state.auto_segment_on_load = self.auto_segment_on_load;
        state.show_analysis_overlay = self.show_analysis_overlay;
        state.sim_arch_form = self.sim_arch_form;
        state.sim_show_ideal_curve = self.sim_show_ideal_curve;
        state.sim_show_vertical_axes = self.sim_show_vertical_axes;
        state.sim_show_3d_roots = self.sim_show_3d_roots;
        state.sim_natural_color = self.sim_natural_color;
        state.base_style = self.base_style;
        state.base_height_mm = self.base_height_mm.clamp(2.0, 25.0);
        state.base_hollow = self.base_hollow;
        state.base_wall_mm = self.base_wall_mm.clamp(1.5, 4.5);

        let seg_p = self.seg_onnx_path.trim();
        if !seg_p.is_empty() && std::path::Path::new(seg_p).exists() {
            state.seg_onnx_path = seg_p.to_string();
        }
        let ceph_p = self.ceph_onnx_path.trim();
        if !ceph_p.is_empty() && std::path::Path::new(ceph_p).exists() {
            state.ceph_ui.onnx_model_path = ceph_p.to_string();
        }
        state.dicom_ui.dicom_root_dir = self
            .dicom_root_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        state.clinic_name = self.clinic_name.clone();
        state.doctor_name = self.doctor_name.clone();
        let logo_p = self.clinic_logo_path.trim();
        state.clinic_logo_path = if !logo_p.is_empty() && std::path::Path::new(logo_p).exists() {
            logo_p.to_string()
        } else {
            String::new()
        };
        state.clinic_logo_cache = None;
        state.clinical_theme = self.clinical_theme;
        state.ceph_ui.custom_defs = self.custom_ceph_defs.clone();
        if !self.ceph_export_panels.is_empty() {
            state.ceph_ui.export_panels = self.ceph_export_panels.clone();
        }
        state.ceph_ui.export_include_profilogram = self.ceph_export_include_profilogram;
        state.ceph_ui.export_include_custom = self.ceph_export_include_custom;
    }

    fn to_json_string(&self) -> Result<String, serde_json::Error> {
        let val = json!({
            "version": 1,
            "intermolar_criterion": self.intermolar_criterion.as_id(),
            "missing_tooth_policy": self.missing_tooth_policy.as_id(),
            "auto_segment_on_load": self.auto_segment_on_load,
            "show_analysis_overlay": self.show_analysis_overlay,
            "sim_arch_form": arch_form_to_id(self.sim_arch_form),
            "sim_show_ideal_curve": self.sim_show_ideal_curve,
            "sim_show_vertical_axes": self.sim_show_vertical_axes,
            "sim_show_3d_roots": self.sim_show_3d_roots,
            "sim_natural_color": self.sim_natural_color,
            "base_style": base_style_to_id(self.base_style),
            "base_height_mm": self.base_height_mm,
            "base_hollow": self.base_hollow,
            "base_wall_mm": self.base_wall_mm,
            "seg_onnx_path": self.seg_onnx_path,
            "ceph_onnx_path": self.ceph_onnx_path,
            "dicom_root_dir": self.dicom_root_dir,
            "clinic_name": self.clinic_name,
            "doctor_name": self.doctor_name,
            "clinic_logo_path": self.clinic_logo_path,
            "clinical_theme": self.clinical_theme.as_id(),
            "ceph_export_panels": self
                .ceph_export_panels
                .iter()
                .map(|&(panel, enabled)| {
                    json!({
                        "panel": panel.as_id(),
                        "enabled": enabled,
                    })
                })
                .collect::<Vec<_>>(),
            "ceph_export_include_profilogram": self.ceph_export_include_profilogram,
            "ceph_export_include_custom": self.ceph_export_include_custom,
            "custom_ceph_defs": self
                .custom_ceph_defs
                .iter()
                .map(|d| {
                    json!({
                        "name": d.name,
                        "kind": d.kind.as_id(),
                        "landmarks": d.landmarks.iter().map(|id| id.info().code).collect::<Vec<_>>(),
                        "norm": d.norm.map(|(m, s)| json!([m, s])),
                    })
                })
                .collect::<Vec<_>>(),
        });
        serde_json::to_string_pretty(&val)
    }

    fn from_json_str(raw: &str, defaults: &Self) -> Option<Self> {
        let v: Value = serde_json::from_str(raw).ok()?;
        let obj = v.as_object()?;
        let get_bool = |k: &str, d: bool| obj.get(k).and_then(Value::as_bool).unwrap_or(d);
        let get_f64 = |k: &str, d: f64| {
            obj.get(k)
                .and_then(Value::as_f64)
                .filter(|x| x.is_finite())
                .unwrap_or(d)
        };
        let get_str =
            |k: &str, d: &str| obj.get(k).and_then(Value::as_str).unwrap_or(d).to_string();

        Some(Self {
            intermolar_criterion: obj
                .get("intermolar_criterion")
                .and_then(Value::as_str)
                .map(IntermolarCriterion::from_id)
                .unwrap_or(defaults.intermolar_criterion),
            missing_tooth_policy: obj
                .get("missing_tooth_policy")
                .and_then(Value::as_str)
                .map(MissingToothPolicy::from_id)
                .unwrap_or(defaults.missing_tooth_policy),
            auto_segment_on_load: get_bool("auto_segment_on_load", defaults.auto_segment_on_load),
            show_analysis_overlay: get_bool(
                "show_analysis_overlay",
                defaults.show_analysis_overlay,
            ),
            sim_arch_form: obj
                .get("sim_arch_form")
                .and_then(Value::as_str)
                .map(arch_form_from_id)
                .unwrap_or(defaults.sim_arch_form),
            sim_show_ideal_curve: get_bool("sim_show_ideal_curve", defaults.sim_show_ideal_curve),
            sim_show_vertical_axes: get_bool(
                "sim_show_vertical_axes",
                defaults.sim_show_vertical_axes,
            ),
            sim_show_3d_roots: get_bool("sim_show_3d_roots", defaults.sim_show_3d_roots),
            sim_natural_color: get_bool("sim_natural_color", defaults.sim_natural_color),
            base_style: obj
                .get("base_style")
                .and_then(Value::as_str)
                .map(base_style_from_id)
                .unwrap_or(defaults.base_style),
            base_height_mm: get_f64("base_height_mm", defaults.base_height_mm),
            base_hollow: get_bool("base_hollow", defaults.base_hollow),
            base_wall_mm: get_f64("base_wall_mm", defaults.base_wall_mm),
            seg_onnx_path: get_str("seg_onnx_path", &defaults.seg_onnx_path),
            ceph_onnx_path: get_str("ceph_onnx_path", &defaults.ceph_onnx_path),
            dicom_root_dir: obj
                .get("dicom_root_dir")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            clinic_name: get_str("clinic_name", &defaults.clinic_name),
            doctor_name: get_str("doctor_name", &defaults.doctor_name),
            clinic_logo_path: get_str("clinic_logo_path", &defaults.clinic_logo_path),
            clinical_theme: obj
                .get("clinical_theme")
                .and_then(Value::as_str)
                .map(crate::theme::ClinicalTheme::from_id)
                .unwrap_or(defaults.clinical_theme),
            ceph_export_panels: obj
                .get("ceph_export_panels")
                .and_then(Value::as_array)
                .map(|arr| {
                    let mut out: Vec<(CephPanel, bool)> = Vec::new();
                    for item in arr {
                        let Some(o) = item.as_object() else {
                            continue;
                        };
                        let Some(panel) = o
                            .get("panel")
                            .and_then(Value::as_str)
                            .and_then(CephPanel::from_id)
                        else {
                            continue;
                        };
                        let enabled = o.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        if !out.iter().any(|&(p, _)| p == panel) {
                            out.push((panel, enabled));
                        }
                    }
                    for panel in CephPanel::ALL {
                        if !out.iter().any(|&(p, _)| p == panel) {
                            out.push((panel, true));
                        }
                    }
                    out
                })
                .unwrap_or_else(|| defaults.ceph_export_panels.clone()),
            ceph_export_include_profilogram: get_bool(
                "ceph_export_include_profilogram",
                defaults.ceph_export_include_profilogram,
            ),
            ceph_export_include_custom: get_bool(
                "ceph_export_include_custom",
                defaults.ceph_export_include_custom,
            ),
            custom_ceph_defs: obj
                .get("custom_ceph_defs")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let o = item.as_object()?;
                            let name = o.get("name")?.as_str()?.trim().to_string();
                            if name.is_empty() {
                                return None;
                            }
                            let kind = CustomMetricKind::from_id(o.get("kind")?.as_str()?);
                            let landmarks: Vec<LandmarkId> = o
                                .get("landmarks")?
                                .as_array()?
                                .iter()
                                .filter_map(|c| landmark_from_code(c.as_str()?))
                                .collect();
                            if landmarks.len() < kind.arity() {
                                return None;
                            }
                            let norm = o.get("norm").and_then(Value::as_array).and_then(|n| {
                                if n.len() == 2 {
                                    Some((n[0].as_f64()?, n[1].as_f64()?))
                                } else {
                                    None
                                }
                            });
                            Some(CustomCephDef {
                                name,
                                kind,
                                landmarks,
                                norm,
                            })
                        })
                        .collect()
                })
                .unwrap_or_else(|| defaults.custom_ceph_defs.clone()),
        })
    }
}

impl AppState {
    /// Path to persistent clinician preferences (independent of patient/visit snapshots).
    pub fn preferences_path() -> PathBuf {
        Self::vault_root_dir().join("preferences.json")
    }

    pub fn load_user_preferences(&mut self) {
        let path = Self::preferences_path();
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return;
        };
        let defaults = UserPreferences::from_state(self);
        if let Some(prefs) = UserPreferences::from_json_str(&raw, &defaults) {
            prefs.apply_to_state(self);
        }
    }

    pub fn save_user_preferences(&self) {
        let path = Self::preferences_path();
        let Some(parent) = path.parent() else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let Ok(json) = UserPreferences::from_state(self).to_json_string() else {
            return;
        };
        let tmp = parent.join(format!("preferences.json.tmp_{}", std::process::id()));
        if std::fs::write(&tmp, json.as_bytes()).is_err() {
            return;
        }
        #[cfg(windows)]
        {
            if path.exists() {
                let _ = std::fs::remove_file(&path);
            }
        }
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_roundtrip_json() {
        let base = UserPreferences {
            intermolar_criterion: IntermolarCriterion::CentralFossa,
            missing_tooth_policy: MissingToothPolicy::BlockUntilComplete,
            auto_segment_on_load: true,
            show_analysis_overlay: true,
            sim_arch_form: ArchForm::Ovoid,
            sim_show_ideal_curve: true,
            sim_show_vertical_axes: true,
            sim_show_3d_roots: true,
            sim_natural_color: true,
            base_style: BaseStyle::Horseshoe,
            base_height_mm: 5.0,
            base_hollow: false,
            base_wall_mm: 2.5,
            seg_onnx_path: String::new(),
            ceph_onnx_path: String::new(),
            dicom_root_dir: None,
            clinic_name: String::new(),
            doctor_name: String::new(),
            clinic_logo_path: String::new(),
            clinical_theme: crate::theme::ClinicalTheme::DarkRadiology,
            custom_ceph_defs: Vec::new(),
            ceph_export_panels: CephPanel::ALL.into_iter().map(|p| (p, true)).collect(),
            ceph_export_include_profilogram: true,
            ceph_export_include_custom: true,
        };

        let custom = UserPreferences {
            intermolar_criterion: IntermolarCriterion::PalatalGingivalMcNamara,
            missing_tooth_policy: MissingToothPolicy::EstimateContralateral,
            auto_segment_on_load: false,
            show_analysis_overlay: false,
            sim_arch_form: ArchForm::Square,
            sim_show_ideal_curve: false,
            sim_show_vertical_axes: false,
            sim_show_3d_roots: false,
            sim_natural_color: false,
            base_style: BaseStyle::Study,
            base_height_mm: 12.5,
            base_hollow: true,
            base_wall_mm: 3.2,
            seg_onnx_path: "/models/imeshsegnet_17.onnx".to_string(),
            ceph_onnx_path: "/models/cepha29.onnx".to_string(),
            dicom_root_dir: Some("/Volumes/ClinicSSD/DICOM".to_string()),
            clinic_name: "Clínica Ortho".to_string(),
            doctor_name: "Dra. Demo".to_string(),
            clinic_logo_path: "/logos/clinica.png".to_string(),
            clinical_theme: crate::theme::ClinicalTheme::LightClinic,
            custom_ceph_defs: vec![CustomCephDef {
                name: "S–N (mm)".to_string(),
                kind: CustomMetricKind::DistanceMm,
                landmarks: vec![LandmarkId::S, LandmarkId::N],
                norm: Some((71.0, 3.5)),
            }],
            ceph_export_panels: vec![
                (CephPanel::Ricketts, true),
                (CephPanel::Steiner, false),
                (CephPanel::PalatalAndSoftTissue, true),
                (CephPanel::BjorkJarabak, true),
                (CephPanel::McNamara, false),
                (CephPanel::TweedAndWits, true),
                (CephPanel::DownsAndKim, true),
            ],
            ceph_export_include_profilogram: false,
            ceph_export_include_custom: false,
        };

        let json = custom.to_json_string().expect("serialize prefs");
        let parsed = UserPreferences::from_json_str(&json, &base).expect("deserialize prefs");
        assert_eq!(parsed, custom);

        // Partial JSON falls back cleanly to defaults
        let partial =
            UserPreferences::from_json_str(r#"{"intermolar_criterion":"mesiobuccal_cusp"}"#, &base)
                .expect("partial prefs");
        assert_eq!(
            partial.intermolar_criterion,
            IntermolarCriterion::MesiobuccalCusp
        );
        assert_eq!(
            partial.missing_tooth_policy,
            MissingToothPolicy::BlockUntilComplete
        );
        assert_eq!(partial.base_height_mm, 5.0);
    }
}
