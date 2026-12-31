//! Chairside orthodontic outcome simulator (headless, f64).
//!
//! Computes rigid 3D target poses (incompressible mesiodistal placement + vertical axis
//! uprighting + axial derotation + occlusal leveling) per segmented FDI crown along an
//! automatically expanded ideal dental arch curve, with soft gingival margin skinning.

use std::collections::HashMap;
use std::path::Path;

use glam::{DMat3, DQuat, DVec3};

use crate::mesh::{Aabb, ArchKind, TriangleMesh};
use crate::segmentation::{LABEL_GINGIVA, MeshSegmentation};
use crate::tooth_templates::ToothTemplate;

/// Ideal dental arch form presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArchForm {
    #[default]
    Ovoid,
    Square,
    Tapered,
}

impl ArchForm {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ovoid => "Ovoide",
            Self::Square => "Cuadrada",
            Self::Tapered => "Triangular",
        }
    }

    fn exponent(self) -> f64 {
        match self {
            Self::Ovoid => 2.0,
            Self::Square => 2.75,
            Self::Tapered => 1.55,
        }
    }
}

/// Target rigid alignment movement for a single FDI crown.
#[derive(Debug, Clone)]
pub struct ToothAlignmentPlan {
    pub fdi: u8,
    /// Intersection center of the M-D and V-P/V-L mid-crown chords.
    pub pivot: DVec3,
    /// Leveled mesial & distal contact reference points.
    pub contact_m: DVec3,
    pub contact_d: DVec3,
    /// Leveled buccal (vestibular) & palatal/lingual reference points at mid-crown height.
    pub buccal_pt: DVec3,
    pub lingual_pt: DVec3,
    /// Estimated root apex along `-vertical_axis` inside the alveolar process (for visual verification).
    pub root_apex_est: DVec3,
    /// Detected unit vertical (gingival -> occlusal/incisal) long axis of this crown.
    pub vertical_axis: DVec3,
    /// Detected unit mesiodistal axis perpendicular to `vertical_axis`.
    pub mesiodistal_axis: DVec3,
    /// Incompressible mesiodistal width (mm) preserved throughout the simulation.
    pub width_mm: f64,
    pub target_translation: DVec3,
    pub target_rotation: DQuat,
    pub displacement_mm: f64,
    /// Axial derotation around the crown's vertical axis (degrees).
    pub rotation_deg: f64,
    /// Vertical axis tip/torque uprighting correction toward the occlusal plane normal (degrees).
    pub upright_deg: f64,
}

#[derive(Debug, Clone, Copy)]
struct GingivaSkinEntry {
    vertex_idx: usize,
    influences: [(usize, f64); 2],
    total_blend: f64,
}

/// Lightweight alternative alignment plan snapshot sharing the same base STL and 3D roots mesh.
#[derive(Debug, Clone)]
pub struct AlignmentPlanVariant {
    pub name: String,
    pub arch: ArchKind,
    pub arch_form: ArchForm,
    pub plans: Vec<ToothAlignmentPlan>,
    pub ideal_arch_curve: Vec<DVec3>,
    pub arch_expansion_mm: f64,
    pub required_arch_length_mm: f64,
    pub max_displacement_mm: f64,
    pub mean_displacement_mm: f64,
    pub max_rotation_deg: f64,
}

/// Complete chairside alignment simulation for one arch.
#[derive(Debug, Clone)]
pub struct AlignmentSimulation {
    pub arch: ArchKind,
    pub arch_form: ArchForm,
    pub original_positions: Vec<DVec3>,
    pub original_normals: Vec<DVec3>,
    pub plans: Vec<ToothAlignmentPlan>,
    pub ideal_arch_curve: Vec<DVec3>,
    /// Total arch perimeter expansion (mm) applied automatically to accommodate crowding without compressing crowns.
    pub arch_expansion_mm: f64,
    /// Sum of incompressible mesiodistal crown widths + contact clearances (mm).
    pub required_arch_length_mm: f64,
    /// Optional combined 3D anatomical root mesh fitted via Dundee CC-BY crown-to-template ICP.
    pub roots_mesh: Option<TriangleMesh>,
    /// Per-vertex FDI label for `roots_mesh` so every root animates rigidly attached to its crown.
    pub roots_vertex_labels: Vec<u8>,
    pub roots_original_positions: Vec<DVec3>,
    pub roots_original_normals: Vec<DVec3>,
    /// True if at least one tooth was fitted with a 3D crown+root template.
    pub used_3d_templates: bool,
    pub fitted_template_count: usize,
    /// Soft multi-tooth IDW skinning weights for gingival margin & interdental papilla vertices.
    gingiva_skinning: Vec<GingivaSkinEntry>,
}

impl AlignmentSimulation {
    /// Builds an automatic rigid alignment simulation from a segmented arch mesh.
    pub fn build(
        mesh: &TriangleMesh,
        seg: &MeshSegmentation,
        kind: ArchKind,
        arch_form: ArchForm,
    ) -> Option<Self> {
        Self::build_with_templates(mesh, seg, kind, arch_form, &HashMap::new(), None)
    }

    /// Builds an automatic rigid alignment simulation, optionally honoring clinician-measured
    /// mesiodistal endpoints (`fdi -> (p_a, p_b)`) as exact incompressible crown widths & axes.
    pub fn build_with_md_overrides(
        mesh: &TriangleMesh,
        seg: &MeshSegmentation,
        kind: ArchKind,
        arch_form: ArchForm,
        md_overrides: &HashMap<u8, (DVec3, DVec3)>,
    ) -> Option<Self> {
        Self::build_with_templates(mesh, seg, kind, arch_form, md_overrides, None)
    }

    /// Builds an automatic rigid alignment simulation, optionally fitting 3D permanent tooth
    /// crown+root templates (University of Dundee CC-BY `.glb` atlas) from `templates_dir`
    /// via crown-to-crown `trimmed_icp` to recover true 3D anatomical root axes and renderable
    /// 3D root meshes.
    pub fn build_with_templates(
        mesh: &TriangleMesh,
        seg: &MeshSegmentation,
        kind: ArchKind,
        arch_form: ArchForm,
        md_overrides: &HashMap<u8, (DVec3, DVec3)>,
        templates_dir: Option<&Path>,
    ) -> Option<Self> {
        // 1. Group crown vertex indices by FDI label & identify gingival margin vertices per tooth
        let mut tooth_vidxs: HashMap<u8, Vec<usize>> = HashMap::new();
        let mut gingiva_sum = DVec3::ZERO;
        let mut gingiva_count = 0usize;

        for (vi, &lbl) in seg.vertex_labels.iter().enumerate() {
            if lbl == LABEL_GINGIVA {
                gingiva_sum += mesh.positions[vi];
                gingiva_count += 1;
            } else {
                tooth_vidxs.entry(lbl).or_default().push(vi);
            }
        }

        let (right_mid_to_dist, left_mid_to_dist): (&[u8], &[u8]) = match kind {
            ArchKind::Upper => (&[11, 12, 13, 14, 15, 16], &[21, 22, 23, 24, 25, 26]),
            ArchKind::Lower => (&[41, 42, 43, 44, 45, 46], &[31, 32, 33, 34, 35, 36]),
        };
        let ordered_fdi: Vec<u8> = right_mid_to_dist
            .iter()
            .rev()
            .copied()
            .chain(left_mid_to_dist.iter().copied())
            .collect();

        let mut centroids: HashMap<u8, DVec3> = HashMap::new();
        let mut tooth_aabbs: HashMap<u8, Aabb> = HashMap::new();
        for (&fdi, vis) in &tooth_vidxs {
            if vis.len() >= 4 {
                let mut sum = DVec3::ZERO;
                let mut bb = Aabb::EMPTY;
                for &vi in vis {
                    let p = mesh.positions[vi];
                    sum += p;
                    bb.expand_point(p);
                }
                centroids.insert(fdi, sum / (vis.len() as f64));
                tooth_aabbs.insert(fdi, bb);
            }
        }

        let present: Vec<u8> = ordered_fdi
            .iter()
            .copied()
            .filter(|f| centroids.contains_key(f))
            .collect();
        if present.len() < 4 {
            return None;
        }

        // 2. Compute scan-invariant anatomical arch frame: (e_lr, e_ap, n_occ)
        let crown_pts: Vec<DVec3> = present.iter().map(|f| centroids[f]).collect();
        let arch_center = crown_pts.iter().copied().sum::<DVec3>() / (crown_pts.len() as f64);

        // Occlusal plane normal = smallest-variance eigenvector of crown centroids
        let mut n_occ = fit_plane_normal(&crown_pts, arch_center);
        // Orient n_occ toward occlusal/crowns (away from gingiva, or along average crown normals)
        if gingiva_count > 0 {
            let gingiva_center = gingiva_sum / (gingiva_count as f64);
            if (arch_center - gingiva_center).dot(n_occ) < 0.0 {
                n_occ = -n_occ;
            }
        } else {
            let avg_n: DVec3 = present
                .iter()
                .flat_map(|f| tooth_vidxs[f].iter().map(|&vi| mesh.normals[vi]))
                .sum();
            if avg_n.dot(n_occ) < 0.0 {
                n_occ = -n_occ;
            }
        }

        // Anteroposterior axis (e_ap): posterior molars -> anterior incisors, projected onto occlusal plane
        let anterior_fdis = match kind {
            ArchKind::Upper => [11u8, 21, 12, 22],
            ArchKind::Lower => [41u8, 31, 42, 32],
        };
        let posterior_fdis = match kind {
            ArchKind::Upper => [16u8, 26, 15, 25, 14, 24],
            ArchKind::Lower => [46u8, 36, 45, 35, 44, 34],
        };
        let ant_center = mean_of_present(&centroids, &anterior_fdis).unwrap_or(arch_center);
        let post_center = mean_of_present(&centroids, &posterior_fdis).unwrap_or(arch_center);

        let mut ap_vec = ant_center - post_center;
        ap_vec -= n_occ * ap_vec.dot(n_occ);
        let e_ap = if ap_vec.length_squared() > 1e-6 {
            ap_vec.normalize()
        } else {
            // Fallback orthogonal to n_occ
            let ref_v = if n_occ.x.abs() < 0.9 {
                DVec3::X
            } else {
                DVec3::Y
            };
            n_occ.cross(ref_v).normalize()
        };

        // Left-Right axis oriented from right quadrant (16..11 / 46..41) -> left quadrant (21..26 / 31..36)
        let mut e_lr = n_occ.cross(e_ap).normalize();
        let right_mean = mean_of_present(&centroids, right_mid_to_dist);
        let left_mean = mean_of_present(&centroids, left_mid_to_dist);
        if let (Some(rm), Some(lm)) = (right_mean, left_mean)
            && (lm - rm).dot(e_lr) < 0.0
        {
            e_lr = -e_lr;
        }

        let to_arch = |p: DVec3| -> (f64, f64, f64) {
            let d = p - arch_center;
            (d.dot(e_lr), d.dot(e_ap), d.dot(n_occ))
        };
        let from_arch = |lr: f64, ap: f64, occ: f64| -> DVec3 {
            arch_center + e_lr * lr + e_ap * ap + n_occ * occ
        };

        // Median occlusal level (in arch frame)
        let mut occ_vals: Vec<f64> = present.iter().map(|f| to_arch(centroids[f]).2).collect();
        occ_vals.sort_by(|a, b| a.total_cmp(b));
        let occlusal_level = occ_vals[occ_vals.len() / 2];

        // 3. Per-tooth local 3D frame: vertical long axis + incompressible mesiodistal width
        struct ToothLocal {
            fdi: u8,
            pivot: DVec3,
            contact_m: DVec3,
            contact_d: DVec3,
            buccal_pt: DVec3,
            lingual_pt: DVec3,
            root_apex_est: DVec3,
            e_vert: DVec3,
            e_md: DVec3,
            width_mm: f64,
        }

        let width_fallback: HashMap<u8, f64> = seg.tooth_widths_mm.iter().copied().collect();
        let mut locals: HashMap<u8, ToothLocal> = HashMap::with_capacity(present.len());
        let mut roots_positions: Vec<DVec3> = Vec::new();
        let mut roots_indices: Vec<u32> = Vec::new();
        let mut roots_vertex_labels: Vec<u8> = Vec::new();
        let mut fitted_template_count = 0usize;

        for (idx, &fdi) in present.iter().enumerate() {
            let vis = &tooth_vidxs[&fdi];
            let centroid = centroids[&fdi];

            // 3a. Vertical long axis (midline / FACC) from the mesial & distal contact points:
            //     1) Take mesial (P_M) and distal (P_D) contact points at the same height.
            //     2) Trace the line P_M -> P_D and find its exact midpoint M.
            //     3) Launch the perpendicular axis from M in the crown's buccal/labial plane.
            let prev_c = if idx > 0 {
                centroids[&present[idx - 1]]
            } else {
                centroid
            };
            let next_c = if idx + 1 < present.len() {
                centroids[&present[idx + 1]]
            } else {
                centroid
            };
            let mut rough_md = next_c - prev_c;
            rough_md -= n_occ * rough_md.dot(n_occ);
            let rough_md = if rough_md.length_squared() > 1e-6 {
                rough_md.normalize()
            } else {
                e_lr
            };

            let mut h_all: Vec<(f64, usize)> = vis
                .iter()
                .map(|&vi| ((mesh.positions[vi] - arch_center).dot(n_occ), vi))
                .collect();
            h_all.sort_by(|a, b| a.0.total_cmp(&b.0));

            let (min_anat_w, max_anat_w) = anatomical_md_bounds_mm(fdi);
            let (p_m_raw, p_d_raw) = if let Some(&(pa, pb)) = md_overrides.get(&fdi) {
                if (pb - pa).dot(rough_md) >= 0.0 {
                    (pa, pb)
                } else {
                    (pb, pa)
                }
            } else {
                // Mid-crown contact band (35%–75% of crown height along n_occ)
                let b_lo = h_all.len() * 35 / 100;
                let b_hi = (h_all.len() * 75 / 100).max(b_lo + 1);
                let contact_band = &h_all[b_lo..b_hi];

                let mut md_pairs: Vec<(f64, DVec3)> = contact_band
                    .iter()
                    .map(|&(_, vi)| {
                        let p = mesh.positions[vi];
                        ((p - centroid).dot(rough_md), p)
                    })
                    .collect();
                md_pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

                // Outer 10% centroids on each side of the contact band -> stable P_M and P_D
                let end_n = (md_pairs.len() / 10).max(1);
                let pm: DVec3 =
                    md_pairs[..end_n].iter().map(|(_, p)| *p).sum::<DVec3>() / (end_n as f64);
                let pd: DVec3 = md_pairs[md_pairs.len() - end_n..]
                    .iter()
                    .map(|(_, p)| *p)
                    .sum::<DVec3>()
                    / (end_n as f64);
                (pm, pd)
            };

            // Level both contact points to the exact same height along n_occ
            let h_contact =
                0.5 * ((p_m_raw - arch_center).dot(n_occ) + (p_d_raw - arch_center).dot(n_occ));
            let p_m = p_m_raw + n_occ * (h_contact - (p_m_raw - arch_center).dot(n_occ));
            let p_d = p_d_raw + n_occ * (h_contact - (p_d_raw - arch_center).dot(n_occ));

            // Midpoint M of the leveled mesial-distal contact chord
            let m_contact = 0.5 * (p_m + p_d);
            let t_md = {
                let d = (p_d - p_m).normalize_or_zero();
                if d.length_squared() > 0.5 {
                    d
                } else {
                    rough_md
                }
            };

            // Outward buccal/vestibular normal of the crown (pointing away from arch interior)
            let mut outward = t_md.cross(n_occ).normalize_or_zero();
            if outward.dot(centroid - arch_center) < 0.0 {
                outward = -outward;
            }

            // Find the true palatal/lingual (P_L) and vestibular (P_B) color boundaries of this
            // segmented tooth across ALL its colored vertices (central mesiodistal strip so the
            // line goes straight from where the palatal/lingual color ends to the farthest
            // vestibular point of the tooth).
            let mut half_span_md = 0.0f64;
            for &vi in vis {
                let d_md = (mesh.positions[vi] - m_contact).dot(t_md).abs();
                if d_md > half_span_md {
                    half_span_md = d_md;
                }
            }
            let strip_half_w = (half_span_md * 0.45).max(1.5);

            let mut bl_pairs: Vec<(f64, DVec3)> = vis
                .iter()
                .filter_map(|&vi| {
                    let p = mesh.positions[vi];
                    if (p - m_contact).dot(t_md).abs() <= strip_half_w {
                        Some(((p - m_contact).dot(outward), p))
                    } else {
                        None
                    }
                })
                .collect();
            // Fallback to all colored vertices if the central strip is somehow sparse
            if bl_pairs.len() < 12 {
                bl_pairs = vis
                    .iter()
                    .map(|&vi| {
                        let p = mesh.positions[vi];
                        ((p - m_contact).dot(outward), p)
                    })
                    .collect();
            }
            bl_pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

            // Use extreme 5% along outward axis -> reaches the exact palatal/lingual & vestibular color ends
            let bl_end_n = (bl_pairs.len() * 5 / 100).max(1);
            let p_l_proj: f64 = bl_pairs[..bl_end_n]
                .iter()
                .map(|(proj, _)| *proj)
                .sum::<f64>()
                / (bl_end_n as f64);
            let p_b_proj: f64 = bl_pairs[bl_pairs.len() - bl_end_n..]
                .iter()
                .map(|(proj, _)| *proj)
                .sum::<f64>()
                / (bl_end_n as f64);

            // Straight line strictly perpendicular to M-D chord through M at height h_contact
            let p_l = m_contact + outward * p_l_proj;
            let p_b = m_contact + outward * p_b_proj;
            let m_bl = 0.5 * (p_b + p_l);

            // Crown center = midpoint combining M-D contact chord and full V-P/V-L chord
            let mut axis_center = 0.5 * (m_contact + m_bl);

            let mut lab_n_sum = DVec3::ZERO;
            for &vi in vis {
                let vn = mesh.normals[vi];
                if vn.dot(outward) > 0.35 {
                    lab_n_sum += vn;
                }
            }
            // Keep the labial normal mostly horizontal so molar buccal cusp slopes don't push
            // the estimated root apex buccally outside the alveolar ridge
            let n_lab = if lab_n_sum.length_squared() > 1e-6 {
                let raw = lab_n_sum.normalize();
                let mut horiz = raw - n_occ * raw.dot(n_occ);
                if horiz.length_squared() > 0.1 {
                    horiz = horiz.normalize();
                    let vertical_component = raw.dot(n_occ).clamp(-0.22, 0.22);
                    (horiz + n_occ * vertical_component).normalize()
                } else {
                    outward
                }
            } else {
                outward
            };

            // Initial perpendicular axis launched from the M-D / V-P-L intersection center
            let mut v_perp = n_lab.cross(t_md).normalize_or_zero();
            if v_perp.dot(n_occ) < 0.0 {
                v_perp = -v_perp;
            }
            let init_vert = if v_perp.length_squared() > 0.5 && v_perp.dot(n_occ) > 0.78 {
                v_perp
            } else if v_perp.length_squared() > 0.5 && v_perp.dot(n_occ) > 0.45 {
                (v_perp * 0.4 + n_occ * 0.6).normalize()
            } else {
                n_occ
            };

            // Refine vertical midline (especially for incisors & canines) by fitting the
            // bilateral symmetry axis across 16 horizontal slices of the labial crown silhouette:
            //   x_mid(y) = 0.5 * (x_min(y) + x_max(y))  =>  OLS line x = x0 + m * y
            // This ensures cutting the crown along the vertical line splits it symmetrically
            // from cervical margin all the way to the incisal edge.
            let (mut e_vert, sym_shift_md) = refine_bilateral_symmetry_axis(
                &mesh.positions,
                vis,
                axis_center,
                t_md,
                init_vert,
                n_occ,
            );
            axis_center += t_md * sym_shift_md;

            // Typical anatomical distance from mid-crown center to root apex (Wheeler's Dental Anatomy)
            let norm = andrews_norm_for_fdi(fdi);
            let mut root_apex_est = axis_center - e_vert * norm.root_len_mm;

            let mut tan_hint = next_c - prev_c;
            tan_hint -= e_vert * tan_hint.dot(e_vert);
            let tan_hint = if tan_hint.length_squared() > 1e-6 {
                tan_hint.normalize()
            } else {
                e_lr
            };

            // 3b. Exact incompressible mesiodistal width & pivot:
            //     Keep `m_contact` (the leveled M-D contact midpoint) on the ideal arch curve so
            //     incisors retract naturally to the curve instead of protruding labially, while
            //     rotating around the crown's true center (`axis_center`).
            let (e_md, width_mm, pivot) = if let Some(&(pa, pb)) = md_overrides.get(&fdi) {
                let w = (pb - pa).length().clamp(min_anat_w, max_anat_w);
                let mut md_dir = t_md;
                if md_dir.dot(tan_hint) < 0.0 {
                    md_dir = -md_dir;
                }
                (md_dir, w, m_contact)
            } else {
                let u_loc = tan_hint;
                let v_loc = e_vert.cross(u_loc).normalize();
                let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
                for &vi in vis {
                    let d = mesh.positions[vi] - centroid;
                    let x = d.dot(u_loc);
                    let y = d.dot(v_loc);
                    sxx += x * x;
                    sxy += x * y;
                    syy += y * y;
                }
                let trace = sxx + syy;
                let det_term = ((sxx - syy).powi(2) + 4.0 * sxy * sxy).sqrt();
                let lam1 = 0.5 * (trace + det_term);
                let lam2 = (0.5 * (trace - det_term)).max(1e-9);
                let ratio = lam1 / lam2;

                // Only trust PCA mesiodistal axis on clearly elongated anterior crowns (incisors/canines)
                // when it agrees within ~35° of the arch tangent. On premolars/molars, buccolingual
                // width often exceeds mesiodistal width, so PCA would pick the 90°-rotated axis!
                let is_anterior = matches!(fdi % 10, 1..=3);
                let mut md_dir = if is_anterior && ratio >= 1.35 {
                    let ang = 0.5 * (2.0 * sxy).atan2(sxx - syy);
                    let pca_dir = (u_loc * ang.cos() + v_loc * ang.sin()).normalize();
                    if pca_dir.dot(tan_hint).abs() >= 35.0_f64.to_radians().cos() {
                        pca_dir
                    } else {
                        tan_hint
                    }
                } else {
                    tan_hint
                };
                if md_dir.dot(tan_hint) < 0.0 {
                    md_dir = -md_dir;
                }

                // Use the actual leveled mesial-to-distal contact chord width (P_M -> P_D)
                // so adjacent teeth touch tightly without leaving artificial diastemas!
                let contact_w = (p_d - p_m).length();
                let measured_w = if contact_w > min_anat_w * 0.7 {
                    contact_w.clamp(min_anat_w, max_anat_w)
                } else {
                    let mut projs: Vec<f64> = vis
                        .iter()
                        .map(|&vi| (mesh.positions[vi] - centroid).dot(md_dir))
                        .collect();
                    projs.sort_by(|a, b| a.total_cmp(b));
                    let p_lo = projs[projs.len() * 5 / 100];
                    let p_hi = projs[(projs.len() * 95 / 100).min(projs.len() - 1)];
                    (p_hi - p_lo).clamp(min_anat_w, max_anat_w)
                };
                let w = measured_w;
                let _ = &width_fallback;

                // Keep pivot aligned along the symmetry-refined vertical axis at `m_contact` height
                // so the M-D contact chord lands tangentially ON the green ideal arch curve!
                let shift_along_md = (axis_center - m_contact).dot(t_md);
                (md_dir, w, m_contact + t_md * shift_along_md)
            };

            // 3c. Optional 3D Crown+Root Template Matching (University of Dundee CC-BY atlas):
            //     Registers the 3D permanent tooth template crown onto this segmented crown via
            //     trimmed ICP to recover the true 3D anatomical long axis, root apex, and 3D root mesh.
            if let Some(dir) = templates_dir
                && let Some(tpl) = ToothTemplate::load_for_fdi(dir, fdi)
            {
                let pat_crown_pts: Vec<DVec3> = vis.iter().map(|&vi| mesh.positions[vi]).collect();
                let fitted = tpl.fit_to_patient_crown(
                    &pat_crown_pts,
                    axis_center,
                    e_md,
                    outward,
                    e_vert,
                    width_mm,
                );
                if fitted.vertical_axis.dot(n_occ) > 0.55 {
                    e_vert = fitted.vertical_axis;
                    root_apex_est = fitted.root_apex;
                }
                let base_v = roots_positions.len() as u32;
                roots_positions.extend_from_slice(&fitted.root_mesh.positions);
                roots_vertex_labels.resize(roots_positions.len(), fdi);
                for &idx_v in &fitted.root_mesh.indices {
                    roots_indices.push(base_v + idx_v);
                }
                fitted_template_count += 1;
            }

            locals.insert(
                fdi,
                ToothLocal {
                    fdi,
                    pivot,
                    contact_m: p_m,
                    contact_d: p_d,
                    buccal_pt: p_b,
                    lingual_pt: p_l,
                    root_apex_est,
                    e_vert,
                    e_md,
                    width_mm,
                },
            );
        }

        // 4. Fit base arch dimensions & compute exact incompressible arc length per side from midline
        let mut lr_min = f64::INFINITY;
        let mut lr_max = f64::NEG_INFINITY;
        let mut ap_min = f64::INFINITY;
        let mut ap_max = f64::NEG_INFINITY;
        for &fdi in &present {
            let (lr, ap, _) = to_arch(locals[&fdi].pivot);
            lr_min = lr_min.min(lr);
            lr_max = lr_max.max(lr);
            ap_min = ap_min.min(ap);
            ap_max = ap_max.max(ap);
        }

        // Midline LR anchored between central incisors if both present, else arch horizontal center
        let lr_mid = match (
            locals.get(&right_mid_to_dist[0]),
            locals.get(&left_mid_to_dist[0]),
        ) {
            (Some(r1), Some(l1)) => 0.5 * (to_arch(r1.pivot).0 + to_arch(l1.pivot).0),
            _ => 0.5 * (lr_min + lr_max),
        };
        let base_half_w = ((lr_max - lr_min) * 0.5).max(16.0);
        let base_depth = (ap_max - ap_min).max(18.0);
        let exp = arch_form.exponent();
        let contact_gap = 0.0; // Tight natural interproximal contact (zero artificial diastema)

        // Build cumulative arc-length offsets from midline (s = 0) outward on each quadrant
        // using EXACT incompressible mesiodistal widths (never scaled down!).
        let right_present: Vec<u8> = right_mid_to_dist
            .iter()
            .copied()
            .filter(|f| locals.contains_key(f))
            .collect();
        let left_present: Vec<u8> = left_mid_to_dist
            .iter()
            .copied()
            .filter(|f| locals.contains_key(f))
            .collect();

        let mut target_s_from_mid: HashMap<u8, f64> = HashMap::new();
        let mut cursor_r = 0.0;
        let mut last_center_r = 0.0;
        for &fdi in &right_present {
            let w = locals[&fdi].width_mm;
            let c_pos = cursor_r + 0.5 * w;
            target_s_from_mid.insert(fdi, -c_pos);
            last_center_r = c_pos;
            cursor_r += w + contact_gap;
        }
        let mut cursor_l = 0.0;
        let mut last_center_l = 0.0;
        for &fdi in &left_present {
            let w = locals[&fdi].width_mm;
            let c_pos = cursor_l + 0.5 * w;
            target_s_from_mid.insert(fdi, c_pos);
            last_center_l = c_pos;
            cursor_l += w + contact_gap;
        }
        // Arc length from midline to the CENTER of the terminal molar (not its distal surface!)
        let req_half_len = last_center_r.max(last_center_l).max(10.0);
        let required_arch_length_mm = cursor_r + cursor_l;

        // Helper: measure half-arch length for a given (half_w, depth)
        let eval_half_arch_len = |hw: f64, depth: f64| -> f64 {
            let n = 80usize;
            let mut len = 0.0;
            let mut prev = (0.0f64, depth);
            for i in 1..=n {
                let u = (i as f64) / (n as f64);
                let pt = (u * hw, depth * (1.0 - u.powf(exp)));
                len += ((pt.0 - prev.0).powi(2) + (pt.1 - prev.1).powi(2)).sqrt();
                prev = pt;
            }
            len
        };

        let initial_half_len = eval_half_arch_len(base_half_w, base_depth);
        // Binary search minimal expansion (transverse + gentle anterior proinclination)
        // so that half_arch_len >= req_half_len — NEVER compressing the arch!
        let (final_hw, final_depth) = if initial_half_len >= req_half_len {
            (base_half_w, base_depth)
        } else {
            let mut lo = 0.0f64;
            let mut hi = 1.0f64;
            while eval_half_arch_len(
                base_half_w * (1.0 + 0.45 * hi),
                base_depth * (1.0 + 0.35 * hi),
            ) < req_half_len
                && hi < 4.0
            {
                hi *= 1.5;
            }
            for _ in 0..28 {
                let mid = 0.5 * (lo + hi);
                let hw = base_half_w * (1.0 + 0.45 * mid);
                let dp = base_depth * (1.0 + 0.35 * mid);
                if eval_half_arch_len(hw, dp) < req_half_len {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            (
                base_half_w * (1.0 + 0.45 * hi),
                base_depth * (1.0 + 0.35 * hi),
            )
        };
        let final_half_len = eval_half_arch_len(final_hw, final_depth);
        let arch_expansion_mm = ((final_half_len - initial_half_len) * 2.0).max(0.0);

        // Anchor anterior apex near ap_max (keeping incisors grounded in alveolar bone)
        // and expand gently posteriorly/transversely instead of pushing incisors 5+ mm forward!
        let half_samples = 80usize;
        let total_samples = half_samples * 2;
        let mut curve_2d = Vec::with_capacity(total_samples + 1);
        let mut signed_s = vec![0.0f64; total_samples + 1];

        for i in 0..=total_samples {
            let u = -1.0 + 2.0 * (i as f64) / (total_samples as f64);
            let lr = lr_mid + u * final_hw;
            let ap = ap_max - final_depth * u.abs().powf(exp);
            curve_2d.push((lr, ap));
        }
        // Accumulate arc-length from center index (half_samples) outward to + and -
        for i in (half_samples + 1)..=total_samples {
            let p0 = curve_2d[i - 1];
            let p1 = curve_2d[i];
            let d = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
            signed_s[i] = signed_s[i - 1] + d;
        }
        for i in (0..half_samples).rev() {
            let p0 = curve_2d[i + 1];
            let p1 = curve_2d[i];
            let d = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
            signed_s[i] = signed_s[i + 1] - d;
        }

        let ideal_arch_curve: Vec<DVec3> = curve_2d
            .iter()
            .map(|&(lr, ap)| from_arch(lr, ap, occlusal_level))
            .collect();

        // Sample point & unit tangent (in right->left direction) at signed arc length `s`
        let sample_signed_s = |s: f64| -> ((f64, f64), (f64, f64)) {
            let s = s.clamp(signed_s[0], signed_s[total_samples]);
            let idx = signed_s
                .partition_point(|&val| val < s)
                .clamp(1, total_samples);
            let s0 = signed_s[idx - 1];
            let s1 = signed_s[idx];
            let frac = if (s1 - s0) > 1e-9 {
                (s - s0) / (s1 - s0)
            } else {
                0.0
            };
            let p0 = curve_2d[idx - 1];
            let p1 = curve_2d[idx];
            let lr = p0.0 + (p1.0 - p0.0) * frac;
            let ap = p0.1 + (p1.1 - p0.1) * frac;
            let dlr = p1.0 - p0.0;
            let dap = p1.1 - p0.1;
            let len = (dlr * dlr + dap * dap).sqrt().max(1e-9);
            ((lr, ap), (dlr / len, dap / len))
        };

        // 5. Compute rigid 3D target pose (uprighting + axial derotation + exact curve placement)
        let mut plans = Vec::with_capacity(present.len());

        for &fdi in &present {
            let loc = &locals[&fdi];
            let s = target_s_from_mid[&fdi];
            let ((tlr, tap), (tan_lr, tan_ap)) = sample_signed_s(s);

            let target_pos = from_arch(tlr, tap, occlusal_level);
            let (_, _, cur_occ) = to_arch(loc.pivot);
            // Smooth occlusal leveling (75% toward median occlusal plane) while keeping exact (lr, ap)
            let leveled_occ = cur_occ + (occlusal_level - cur_occ) * 0.75;
            let target_pivot = from_arch(tlr, tap, leveled_occ);
            let target_translation = target_pivot - loc.pivot;
            let _ = target_pos;

            // Step A: Orthodontic vertical/long axis alignment toward Andrews (1972) normative
            //         tip (mesiodistal angulation) & torque (buccolingual inclination) along the curve.
            let norm = andrews_norm_for_fdi(loc.fdi);
            let t_md = (e_lr * tan_lr + e_ap * tan_ap).normalize();
            // Right quadrant (1x / 4x): tangent points right->left (toward midline = mesial).
            // Left quadrant (2x / 3x): tangent points toward left (distal), so flip for mesial.
            let is_right_quad = matches!(loc.fdi / 10, 1 | 4);
            let t_mesial = if is_right_quad { t_md } else { -t_md };
            let mut t_buccal = t_md.cross(n_occ).normalize_or_zero();
            if t_buccal.dot(from_arch(tlr, tap, leveled_occ) - arch_center) < 0.0 {
                t_buccal = -t_buccal;
            }
            // Positive Andrews tip -> crown inclines mesially (root moves distally).
            // Positive Andrews torque -> crown inclines labially/buccally (root moves palatally/lingually).
            // Note: apply a gentle 0.5x scaling for the target torque offset so crown-based axis
            // estimates stay conservative without over-torquing.
            let q_tip = DQuat::from_axis_angle(
                n_occ.cross(t_mesial).normalize_or_zero(),
                norm.tip_deg.to_radians(),
            );
            let q_torque = DQuat::from_axis_angle(
                n_occ.cross(t_buccal).normalize_or_zero(),
                (norm.torque_deg * 0.5).to_radians(),
            );
            let target_vert = (q_torque * q_tip * n_occ).normalize_or_zero();

            let dot_v = loc.e_vert.dot(target_vert).clamp(-1.0, 1.0);
            let raw_up_ang = dot_v.acos();
            let clamped_up_ang = raw_up_ang.min(12.0_f64.to_radians());
            let q_upright = if raw_up_ang > 1e-4 {
                let axis = loc.e_vert.cross(target_vert).normalize_or_zero();
                if axis.length_squared() > 0.5 {
                    DQuat::from_axis_angle(axis, clamped_up_ang)
                } else {
                    DQuat::IDENTITY
                }
            } else {
                DQuat::IDENTITY
            };

            // Step B: Axial derotation around n_occ (25 deg max anterior, 15 deg max posterior)
            let md_after_up = q_upright * loc.e_md;
            let mut md_proj = md_after_up - n_occ * md_after_up.dot(n_occ);
            let max_rot_deg = if matches!(loc.fdi % 10, 1..=3) {
                25.0_f64
            } else {
                15.0_f64
            };

            let (q_axial, axial_deg) = if md_proj.length_squared() > 1e-6 {
                md_proj = md_proj.normalize();
                let sin_a = md_proj.cross(t_md).dot(n_occ);
                let cos_a = md_proj.dot(t_md);
                let raw_ang = sin_a.atan2(cos_a);
                let clamped_ang =
                    raw_ang.clamp(-max_rot_deg.to_radians(), max_rot_deg.to_radians());
                (
                    DQuat::from_axis_angle(n_occ, clamped_ang),
                    clamped_ang.to_degrees().abs(),
                )
            } else {
                (DQuat::IDENTITY, 0.0)
            };

            let target_rotation = (q_axial * q_upright).normalize();

            plans.push(ToothAlignmentPlan {
                fdi: loc.fdi,
                pivot: loc.pivot,
                contact_m: loc.contact_m,
                contact_d: loc.contact_d,
                buccal_pt: loc.buccal_pt,
                lingual_pt: loc.lingual_pt,
                root_apex_est: loc.root_apex_est,
                vertical_axis: loc.e_vert,
                mesiodistal_axis: loc.e_md,
                width_mm: loc.width_mm,
                target_translation,
                target_rotation,
                displacement_mm: target_translation.length(),
                rotation_deg: axial_deg,
                upright_deg: clamped_up_ang.to_degrees(),
            });
        }

        // 6. Precompute smooth multi-tooth IDW gingival skinning (<= 3.8 mm from up to 2 nearest crowns)
        //    so interdental papillae stretch continuously instead of tearing between adjacent teeth!
        let mut gingiva_skinning = Vec::new();
        let skin_radius = 3.8f64;
        let skin_r2 = skin_radius * skin_radius;
        let plan_aabbs: Vec<Aabb> = plans.iter().map(|p| tooth_aabbs[&p.fdi]).collect();

        for (vi, &lbl) in seg.vertex_labels.iter().enumerate() {
            if lbl != LABEL_GINGIVA {
                continue;
            }
            let p = mesh.positions[vi];
            let mut best = [(usize::MAX, f64::INFINITY); 2];
            for (pi, bb) in plan_aabbs.iter().enumerate() {
                let d2 = point_to_aabb_dist_sq(p, bb);
                if d2 < skin_r2 {
                    if d2 < best[0].1 {
                        best[1] = best[0];
                        best[0] = (pi, d2);
                    } else if d2 < best[1].1 {
                        best[1] = (pi, d2);
                    }
                }
            }
            if best[0].0 != usize::MAX {
                let d0 = best[0].1.sqrt();
                let u0 = (1.0 - d0 / skin_radius).clamp(0.0, 1.0);
                let total_blend = u0 * u0 * (3.0 - 2.0 * u0) * 0.92;
                if total_blend > 0.01 {
                    let w0 = 1.0 / (d0 + 0.35);
                    if best[1].0 != usize::MAX {
                        let d1 = best[1].1.sqrt();
                        let w1 = 1.0 / (d1 + 0.35);
                        let inv = 1.0 / (w0 + w1);
                        gingiva_skinning.push(GingivaSkinEntry {
                            vertex_idx: vi,
                            influences: [(best[0].0, w0 * inv), (best[1].0, w1 * inv)],
                            total_blend,
                        });
                    } else {
                        gingiva_skinning.push(GingivaSkinEntry {
                            vertex_idx: vi,
                            influences: [(best[0].0, 1.0), (best[0].0, 0.0)],
                            total_blend,
                        });
                    }
                }
            }
        }

        let roots_mesh = if !roots_positions.is_empty() && !roots_indices.is_empty() {
            TriangleMesh::from_indexed("anatomical_roots", roots_positions, roots_indices).ok()
        } else {
            None
        };
        let roots_original_positions = roots_mesh
            .as_ref()
            .map(|m| m.positions.clone())
            .unwrap_or_default();
        let roots_original_normals = roots_mesh
            .as_ref()
            .map(|m| m.normals.clone())
            .unwrap_or_default();

        Some(Self {
            arch: kind,
            arch_form,
            original_positions: mesh.positions.clone(),
            original_normals: mesh.normals.clone(),
            plans,
            ideal_arch_curve,
            arch_expansion_mm,
            required_arch_length_mm,
            roots_mesh,
            roots_vertex_labels,
            roots_original_positions,
            roots_original_normals,
            used_3d_templates: fitted_template_count > 0,
            fitted_template_count,
            gingiva_skinning,
        })
    }

    /// Applies interpolated rigid tooth alignment at `progress` in `[0.0, 1.0]` directly onto `mesh`.
    pub fn apply_at_progress(&self, mesh: &mut TriangleMesh, vertex_labels: &[u8], progress: f64) {
        let t = progress.clamp(0.0, 1.0);
        let smooth_t = t * t * (3.0 - 2.0 * t);

        if mesh.positions.len() != self.original_positions.len()
            || vertex_labels.len() != mesh.positions.len()
        {
            return;
        }

        // Stack-allocated O(1) lookup by FDI label (11..48 < 64) — zero SipHash per vertex!
        let mut plan_lookup: [Option<(DVec3, DVec3, DQuat)>; 64] = [None; 64];
        let mut plan_xforms: Vec<(DVec3, DVec3, DQuat)> = Vec::with_capacity(self.plans.len());
        for p in &self.plans {
            let trans = p.target_translation * smooth_t;
            let rot = DQuat::IDENTITY.slerp(p.target_rotation, smooth_t);
            if (p.fdi as usize) < 64 {
                plan_lookup[p.fdi as usize] = Some((p.pivot, trans, rot));
            }
            plan_xforms.push((p.pivot, trans, rot));
        }

        // First pass: rigid transform on all crown vertices; restore base gingiva
        for i in 0..mesh.positions.len() {
            let orig_p = self.original_positions[i];
            let orig_n = self.original_normals[i];
            let lbl = vertex_labels[i] as usize;
            if let Some((pivot, trans, rot)) = plan_lookup.get(lbl).copied().flatten() {
                mesh.positions[i] = pivot + rot * (orig_p - pivot) + trans;
                mesh.normals[i] = (rot * orig_n).normalize_or_zero();
            } else {
                mesh.positions[i] = orig_p;
                mesh.normals[i] = orig_n;
            }
        }

        // Second pass: smooth multi-tooth IDW gingival skinning (eliminates stretched papilla strips)
        for entry in &self.gingiva_skinning {
            let orig_p = self.original_positions[entry.vertex_idx];
            let mut blended = DVec3::ZERO;
            for (pi, w) in entry.influences {
                if w > 0.0 {
                    let (pivot, trans, rot) = plan_xforms[pi];
                    let moved = pivot + rot * (orig_p - pivot) + trans;
                    blended += moved * w;
                }
            }
            mesh.positions[entry.vertex_idx] = orig_p.lerp(blended, entry.total_blend);
        }

        let mut aabb = Aabb::EMPTY;
        for &p in &mesh.positions {
            aabb.expand_point(p);
        }
        mesh.aabb = aabb;
    }

    /// Rigidly animates the fitted 3D anatomical roots mesh at `progress` in `[0.0, 1.0]`
    /// so every root moves in lockstep with its segmented crown.
    pub fn apply_roots_at_progress(&self, roots_mesh: &mut TriangleMesh, progress: f64) {
        if roots_mesh.positions.len() != self.roots_original_positions.len()
            || self.roots_vertex_labels.len() != roots_mesh.positions.len()
        {
            return;
        }
        let t = progress.clamp(0.0, 1.0);
        let smooth_t = t * t * (3.0 - 2.0 * t);

        let mut plan_lookup: [Option<(DVec3, DVec3, DQuat)>; 64] = [None; 64];
        for p in &self.plans {
            let trans = p.target_translation * smooth_t;
            let rot = DQuat::IDENTITY.slerp(p.target_rotation, smooth_t);
            if (p.fdi as usize) < 64 {
                plan_lookup[p.fdi as usize] = Some((p.pivot, trans, rot));
            }
        }

        for i in 0..roots_mesh.positions.len() {
            let orig_p = self.roots_original_positions[i];
            let orig_n = self.roots_original_normals[i];
            let lbl = self.roots_vertex_labels[i] as usize;
            if let Some((pivot, trans, rot)) = plan_lookup.get(lbl).copied().flatten() {
                roots_mesh.positions[i] = pivot + rot * (orig_p - pivot) + trans;
                roots_mesh.normals[i] = (rot * orig_n).normalize_or_zero();
            } else {
                roots_mesh.positions[i] = orig_p;
                roots_mesh.normals[i] = orig_n;
            }
        }

        let mut aabb = Aabb::EMPTY;
        for &p in &roots_mesh.positions {
            aabb.expand_point(p);
        }
        roots_mesh.aabb = aabb;
    }

    pub fn max_displacement_mm(&self) -> f64 {
        self.plans
            .iter()
            .map(|p| p.displacement_mm)
            .fold(0.0, f64::max)
    }

    pub fn mean_displacement_mm(&self) -> f64 {
        if self.plans.is_empty() {
            return 0.0;
        }
        self.plans.iter().map(|p| p.displacement_mm).sum::<f64>() / self.plans.len() as f64
    }

    pub fn max_rotation_deg(&self) -> f64 {
        self.plans
            .iter()
            .map(|p| p.rotation_deg)
            .fold(0.0, f64::max)
    }

    pub fn extract_variant(&self, name: impl Into<String>) -> AlignmentPlanVariant {
        AlignmentPlanVariant {
            name: name.into(),
            arch: self.arch,
            arch_form: self.arch_form,
            plans: self.plans.clone(),
            ideal_arch_curve: self.ideal_arch_curve.clone(),
            arch_expansion_mm: self.arch_expansion_mm,
            required_arch_length_mm: self.required_arch_length_mm,
            max_displacement_mm: self.max_displacement_mm(),
            mean_displacement_mm: self.mean_displacement_mm(),
            max_rotation_deg: self.max_rotation_deg(),
        }
    }

    pub fn apply_variant(&mut self, variant: &AlignmentPlanVariant) {
        if self.arch != variant.arch {
            return;
        }
        self.arch_form = variant.arch_form;
        self.plans = variant.plans.clone();
        self.ideal_arch_curve = variant.ideal_arch_curve.clone();
        self.arch_expansion_mm = variant.arch_expansion_mm;
        self.required_arch_length_mm = variant.required_arch_length_mm;
    }

    pub fn max_upright_deg(&self) -> f64 {
        self.plans.iter().map(|p| p.upright_deg).fold(0.0, f64::max)
    }
}

/// Refines a tooth crown's vertical midline by bisecting its labial silhouette into
/// symmetrical mesial/distal halves across 16 horizontal slices (from 12% cervical to 88% incisal).
/// Returns `(refined_vertical_axis, horizontal_shift_along_t_md_mm)`.
fn refine_bilateral_symmetry_axis(
    positions: &[DVec3],
    vis: &[usize],
    center: DVec3,
    t_md: DVec3,
    init_vert: DVec3,
    n_occ: DVec3,
) -> (DVec3, f64) {
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for &vi in vis {
        let y = (positions[vi] - center).dot(init_vert);
        if y < y_min {
            y_min = y;
        }
        if y > y_max {
            y_max = y;
        }
    }
    let y_span = y_max - y_min;
    if y_span < 2.0 {
        return (init_vert, 0.0);
    }

    const SLICES: usize = 16;
    let y_lo = y_min + y_span * 0.12;
    let y_hi = y_max - y_span * 0.12;
    let slice_h = (y_hi - y_lo) / (SLICES as f64);
    if slice_h <= 1e-6 {
        return (init_vert, 0.0);
    }

    let mut min_x = [f64::INFINITY; SLICES];
    let mut max_x = [f64::NEG_INFINITY; SLICES];
    let mut cnt = [0usize; SLICES];

    for &vi in vis {
        let d = positions[vi] - center;
        let y = d.dot(init_vert);
        if y < y_lo || y > y_hi {
            continue;
        }
        let s = (((y - y_lo) / slice_h) as usize).min(SLICES - 1);
        let x = d.dot(t_md);
        if x < min_x[s] {
            min_x[s] = x;
        }
        if x > max_x[s] {
            max_x[s] = x;
        }
        cnt[s] += 1;
    }

    // Collect midpoints `(y_k, x_mid_k)` of well-populated slices
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(SLICES);
    for s in 0..SLICES {
        if cnt[s] >= 6 && min_x[s].is_finite() && max_x[s].is_finite() {
            let y_k = y_lo + (s as f64 + 0.5) * slice_h;
            let x_mid = 0.5 * (min_x[s] + max_x[s]);
            pts.push((y_k, x_mid));
        }
    }
    if pts.len() < 4 {
        return (init_vert, 0.0);
    }

    // OLS fit: x_mid(y) = x0 + slope * y
    let (x0, slope) = fit_line_2d(&pts);

    // One robust IRLS-style trim pass to reject stray gingival margin notches
    let mut residuals: Vec<f64> = pts
        .iter()
        .map(|&(y, x)| (x - (x0 + slope * y)).abs())
        .collect();
    residuals.sort_by(|a, b| a.total_cmp(b));
    let med_res = residuals[residuals.len() / 2].max(0.15);
    let inliers: Vec<(f64, f64)> = pts
        .into_iter()
        .filter(|&(y, x)| (x - (x0 + slope * y)).abs() <= med_res * 2.5)
        .collect();
    let (x0_r, slope_r) = if inliers.len() >= 4 {
        fit_line_2d(&inliers)
    } else {
        (x0, slope)
    };

    // Clamp slope to max ~18 degrees adjustment inside the labial plane
    let max_slope = 18.0_f64.to_radians().tan();
    let clamped_slope = slope_r.clamp(-max_slope, max_slope);
    let refined = (init_vert + t_md * clamped_slope).normalize_or_zero();
    let shift_mm = x0_r.clamp(-1.8, 1.8);

    if refined.length_squared() > 0.5 && refined.dot(n_occ) > 0.65 {
        (refined, shift_mm)
    } else {
        (init_vert, shift_mm)
    }
}

fn fit_line_2d(pts: &[(f64, f64)]) -> (f64, f64) {
    let n = pts.len() as f64;
    let mean_y = pts.iter().map(|&(y, _)| y).sum::<f64>() / n;
    let mean_x = pts.iter().map(|&(_, x)| x).sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for &(y, x) in pts {
        let dy = y - mean_y;
        num += dy * (x - mean_x);
        den += dy * dy;
    }
    let slope = if den > 1e-9 { num / den } else { 0.0 };
    let x0 = mean_x - slope * mean_y;
    (x0, slope)
}

/// Normative crown angulation (tip), inclination (torque), and mean root length per FDI tooth.
/// Sources:
/// - Andrews LF. *The six keys to normal occlusion*. Am J Orthod. 1972;62(3):296–309.
/// - Nelson SJ. *Wheeler's Dental Anatomy, Physiology, and Occlusion* (10th ed.). 2015.
#[derive(Debug, Clone, Copy)]
struct AndrewsToothNorm {
    /// Mesiodistal crown tip (`+` = crown tilted mesially / root tilted distally), degrees.
    tip_deg: f64,
    /// Buccolingual crown torque (`+` = crown facial/buccal / root palatal-lingual), degrees.
    torque_deg: f64,
    /// Approximate root length from mid-crown intersection center to apex (mm).
    root_len_mm: f64,
}

fn andrews_norm_for_fdi(fdi: u8) -> AndrewsToothNorm {
    let tooth_num = fdi % 10;
    let is_upper = matches!(fdi / 10, 1 | 2);
    match (is_upper, tooth_num) {
        // Upper arch (11..17 / 21..27)
        (true, 1) => AndrewsToothNorm {
            tip_deg: 3.5,
            torque_deg: 7.0,
            root_len_mm: 13.0,
        },
        (true, 2) => AndrewsToothNorm {
            tip_deg: 8.0,
            torque_deg: 3.0,
            root_len_mm: 13.0,
        },
        (true, 3) => AndrewsToothNorm {
            tip_deg: 8.5,
            torque_deg: -7.0,
            root_len_mm: 17.0,
        },
        (true, 4) => AndrewsToothNorm {
            tip_deg: 0.0,
            torque_deg: -7.0,
            root_len_mm: 14.0,
        },
        (true, 5) => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -7.0,
            root_len_mm: 14.0,
        },
        (true, 6) => AndrewsToothNorm {
            tip_deg: 5.0,
            torque_deg: -9.0,
            root_len_mm: 12.5,
        },
        (true, 7) => AndrewsToothNorm {
            tip_deg: 5.0,
            torque_deg: -9.0,
            root_len_mm: 11.5,
        },
        // Lower arch (41..47 / 31..37)
        (false, 1) => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -1.0,
            root_len_mm: 12.5,
        },
        (false, 2) => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -1.0,
            root_len_mm: 14.0,
        },
        (false, 3) => AndrewsToothNorm {
            tip_deg: 5.0,
            torque_deg: -11.0,
            root_len_mm: 16.0,
        },
        (false, 4) => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -17.0,
            root_len_mm: 14.0,
        },
        (false, 5) => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -22.0,
            root_len_mm: 14.5,
        },
        (false, 6) => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -30.0,
            root_len_mm: 14.0,
        },
        (false, 7) => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -35.0,
            root_len_mm: 13.0,
        },
        _ => AndrewsToothNorm {
            tip_deg: 2.0,
            torque_deg: -7.0,
            root_len_mm: 13.0,
        },
    }
}

/// Anatomical mesiodistal crown width bounds (mm) per FDI tooth group so stray gingival
/// triangles can never inflate a crown width and open artificial diastemas.
fn anatomical_md_bounds_mm(fdi: u8) -> (f64, f64) {
    let tooth_num = fdi % 10;
    let is_upper = matches!(fdi / 10, 1 | 2);
    match (is_upper, tooth_num) {
        (true, 1) => (7.0, 10.2),
        (true, 2) => (5.2, 8.2),
        (true, 3) => (6.5, 9.2),
        (true, 4 | 5) => (5.8, 8.5),
        (true, 6 | 7) => (8.8, 12.2),
        (false, 1 | 2) => (4.5, 6.8),
        (false, 3) => (5.8, 8.2),
        (false, 4 | 5) => (6.0, 8.5),
        (false, 6 | 7) => (9.2, 12.8),
        _ => (5.0, 11.5),
    }
}

fn mean_of_present(centroids: &HashMap<u8, DVec3>, fdis: &[u8]) -> Option<DVec3> {
    let mut sum = DVec3::ZERO;
    let mut n = 0usize;
    for f in fdis {
        if let Some(&c) = centroids.get(f) {
            sum += c;
            n += 1;
        }
    }
    if n > 0 { Some(sum / (n as f64)) } else { None }
}

#[inline]
fn point_to_aabb_dist_sq(p: DVec3, bb: &Aabb) -> f64 {
    let clamped = p.clamp(bb.min, bb.max);
    p.distance_squared(clamped)
}

/// Computes the best-fit plane normal (smallest-variance eigenvector of 3×3 covariance matrix)
/// via symmetric Jacobi iterations.
fn fit_plane_normal(pts: &[DVec3], center: DVec3) -> DVec3 {
    let mut c = [[0.0f64; 3]; 3];
    for &p in pts {
        let d = p - center;
        let v = [d.x, d.y, d.z];
        for i in 0..3 {
            for j in 0..3 {
                c[i][j] += v[i] * v[j];
            }
        }
    }

    let mut a = c;
    let mut v = DMat3::IDENTITY.to_cols_array_2d();

    for _ in 0..24 {
        // Find largest off-diagonal element
        let (mut p, mut q) = (0, 1);
        let mut max_off = a[0][1].abs();
        if a[0][2].abs() > max_off {
            max_off = a[0][2].abs();
            p = 0;
            q = 2;
        }
        if a[1][2].abs() > max_off {
            max_off = a[1][2].abs();
            p = 1;
            q = 2;
        }
        if max_off < 1e-12 {
            break;
        }

        let phi = 0.5 * (2.0 * a[p][q]).atan2(a[q][q] - a[p][p]);
        let cos = phi.cos();
        let sin = phi.sin();

        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        a[p][p] = cos * cos * app - 2.0 * sin * cos * apq + sin * sin * aqq;
        a[q][q] = sin * sin * app + 2.0 * sin * cos * apq + cos * cos * aqq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;

        for r in 0..3 {
            if r != p && r != q {
                let arp = a[r][p];
                let arq = a[r][q];
                a[r][p] = cos * arp - sin * arq;
                a[p][r] = a[r][p];
                a[r][q] = sin * arp + cos * arq;
                a[q][r] = a[r][q];
            }
        }

        for row in 0..3 {
            let vp = v[p][row];
            let vq = v[q][row];
            v[p][row] = cos * vp - sin * vq;
            v[q][row] = sin * vp + cos * vq;
        }
    }

    // Smallest eigenvalue index -> plane normal
    let mut min_i = 0;
    if a[1][1] < a[min_i][min_i] {
        min_i = 1;
    }
    if a[2][2] < a[min_i][min_i] {
        min_i = 2;
    }
    DVec3::from_array(v[min_i]).normalize_or_zero()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::generate_demo_arch;
    use crate::segmentation::heuristic_arch_segmentation;

    #[test]
    fn simulator_builds_and_restores_exact_original_at_zero() {
        let mut upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        let sim = AlignmentSimulation::build(&upper, &seg, ArchKind::Upper, ArchForm::Ovoid)
            .expect("valid simulation");
        assert!(sim.plans.len() >= 10);

        let orig_first = upper.positions[0];
        sim.apply_at_progress(&mut upper, &seg.vertex_labels, 1.0);
        sim.apply_at_progress(&mut upper, &seg.vertex_labels, 0.0);
        assert!((upper.positions[0] - orig_first).length() < 1e-9);
    }

    #[test]
    fn simulator_preserves_exact_mesiodistal_width_and_never_compresses_arch() {
        let mut upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        let sim = AlignmentSimulation::build(&upper, &seg, ArchKind::Upper, ArchForm::Ovoid)
            .expect("valid simulation");

        // Record original pairwise distances between two extremal vertices of each crown
        let mut crown_pairs: Vec<(u8, usize, usize, f64)> = Vec::new();
        for plan in &sim.plans {
            let vis: Vec<usize> = seg
                .vertex_labels
                .iter()
                .enumerate()
                .filter_map(|(i, &l)| (l == plan.fdi).then_some(i))
                .collect();
            let first = vis[0];
            let last = vis[vis.len() - 1];
            let d0 = upper.positions[first].distance(upper.positions[last]);
            crown_pairs.push((plan.fdi, first, last, d0));
        }

        // Apply full alignment (t = 1.0)
        sim.apply_at_progress(&mut upper, &seg.vertex_labels, 1.0);

        // Every single crown MUST be 100% rigid (exact same internal / mesiodistal distance)
        for (fdi, a, b, d0) in crown_pairs {
            let d1 = upper.positions[a].distance(upper.positions[b]);
            assert!(
                (d1 - d0).abs() < 1e-6,
                "crown {fdi} compressed/deformed: before={d0:.4}, after={d1:.4}"
            );
        }

        // Check adjacent crowns do NOT overlap along the arch (center-to-center >= ~90% of half-width sum,
        // accounting for slight chord vs arc curvature at canines)
        for w in sim.plans.windows(2) {
            let c0 = w[0].pivot + w[0].target_translation;
            let c1 = w[1].pivot + w[1].target_translation;
            let dist = c0.distance(c1);
            let min_expected = 0.5 * (w[0].width_mm + w[1].width_mm) * 0.90;
            assert!(
                dist >= min_expected,
                "crowns {} & {} compressed together: dist={dist:.2} mm < min={min_expected:.2} mm",
                w[0].fdi,
                w[1].fdi
            );
        }
    }

    #[test]
    fn simulator_is_invariant_to_180_deg_scan_rotation() {
        let mut upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        // Rotate entire already-segmented scan 180 degrees around Z so anterior points in opposite direction
        let rot180 = DQuat::from_rotation_z(std::f64::consts::PI);
        for p in &mut upper.positions {
            *p = rot180 * *p;
        }
        for n in &mut upper.normals {
            *n = rot180 * *n;
        }
        let sim = AlignmentSimulation::build(&upper, &seg, ArchKind::Upper, ArchForm::Ovoid)
            .expect("valid simulation even when rotated 180 deg");
        assert!(sim.plans.len() >= 10);
        // Should NOT produce huge bogus displacements from inverted parabola
        assert!(
            sim.max_displacement_mm() < 12.0,
            "unexpected huge displacement on 180-deg rotated scan: {:.2} mm",
            sim.max_displacement_mm()
        );
    }

    #[test]
    fn simulator_uprights_tilted_tooth_vertical_axis() {
        let mut upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        // Tilt central incisor (FDI 11) by 16 degrees around X axis
        let vis11: Vec<usize> = seg
            .vertex_labels
            .iter()
            .enumerate()
            .filter_map(|(i, &l)| (l == 11).then_some(i))
            .collect();
        let center11 =
            vis11.iter().map(|&i| upper.positions[i]).sum::<DVec3>() / (vis11.len() as f64);
        let tilt = DQuat::from_rotation_x(16.0_f64.to_radians());
        for &i in &vis11 {
            upper.positions[i] = center11 + tilt * (upper.positions[i] - center11);
        }

        let sim = AlignmentSimulation::build(&upper, &seg, ArchKind::Upper, ArchForm::Ovoid)
            .expect("valid simulation");
        let plan11 = sim.plans.iter().find(|p| p.fdi == 11).expect("plan for 11");
        assert!(
            plan11.upright_deg >= 4.0 && plan11.upright_deg <= 20.5,
            "expected vertical uprighting correction for tilted FDI 11, got {:.2} deg",
            plan11.upright_deg
        );
    }

    #[test]
    fn alignment_plan_variants_switch_without_duplicating_mesh() {
        let upper = generate_demo_arch(ArchKind::Upper);
        let seg = heuristic_arch_segmentation(&upper, ArchKind::Upper);
        let mut sim = AlignmentSimulation::build(&upper, &seg, ArchKind::Upper, ArchForm::Ovoid)
            .expect("ovoid simulation");
        let v_ovoid = sim.extract_variant("Plan 1 · Ovoide");
        let sim_sq = AlignmentSimulation::build(&upper, &seg, ArchKind::Upper, ArchForm::Square)
            .expect("square simulation");
        let v_square = sim_sq.extract_variant("Plan 2 · Cuadrada");

        sim.apply_variant(&v_square);
        assert_eq!(sim.arch_form, ArchForm::Square);
        assert!((sim.arch_expansion_mm - v_square.arch_expansion_mm).abs() < 1e-9);
        assert_eq!(sim.plans.len(), v_square.plans.len());

        sim.apply_variant(&v_ovoid);
        assert_eq!(sim.arch_form, ArchForm::Ovoid);
        assert!((sim.arch_expansion_mm - v_ovoid.arch_expansion_mm).abs() < 1e-9);
        assert_eq!(sim.original_positions.len(), upper.positions.len());
    }
}
