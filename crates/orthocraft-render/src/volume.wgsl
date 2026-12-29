// Fullscreen 3D CBCT volume raymarching shader (native GPU resolution, 60fps).

struct VolumeUniforms {
    cam_target: vec4<f32>,   // xyz = target (mm), w = half_span (mm)
    fwd: vec4<f32>,          // xyz = forward dir, w = aspect (w/h)
    right: vec4<f32>,        // xyz = right dir, w = radius (mm)
    up: vec4<f32>,           // xyz = up dir, w = step_mm
    vol_size_mm: vec4<f32>,  // xyz = volume extent (mm), w = grad_h (mm)
    hu_info: vec4<f32>,      // x = min_hu, y = range_hu, z = thr_offset_hu, w = mode (0..6)
    thresholds: vec4<f32>,   // x = thr_bone, y = thr_enamel, z = thr_soft, w = thr_air (norm 0..1)
    clip_min: vec4<f32>,     // xyz = normalized [0..1] min crop box
    clip_max: vec4<f32>,     // xyz = normalized [0..1] max crop box
};

@group(0) @binding(0) var<uniform> u: VolumeUniforms;
@group(0) @binding(1) var vol_tex: texture_3d<f32>;
@group(0) @binding(2) var vol_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    let p = pos[vid];
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

fn sample_norm(p_mm: vec3<f32>) -> f32 {
    let uvw = p_mm / max(u.vol_size_mm.xyz, vec3<f32>(1e-4));
    return textureSampleLevel(vol_tex, vol_samp, uvw, 0.0).r;
}

fn inv_aabb(ro: vec3<f32>, rd: vec3<f32>, bmin: vec3<f32>, bmax: vec3<f32>) -> vec2<f32> {
    var tmin = -1e20;
    var tmax = 1e20;
    for (var a = 0; a < 3; a = a + 1) {
        let d = rd[a];
        if (abs(d) < 1e-7) {
            if (ro[a] < bmin[a] || ro[a] > bmax[a]) {
                return vec2<f32>(1.0, -1.0);
            }
        } else {
            let t1 = (bmin[a] - ro[a]) / d;
            let t2 = (bmax[a] - ro[a]) / d;
            tmin = max(tmin, min(t1, t2));
            tmax = min(tmax, max(t1, t2));
        }
    }
    return vec2<f32>(max(tmin, 0.0), tmax);
}

fn density_heatmap_rgb(t: f32) -> vec3<f32> {
    let u_t = clamp(t, 0.0, 1.0);
    if (u_t < 0.33) {
        let s = u_t / 0.33;
        return vec3<f32>(45.0, 120.0 + 115.0 * s, 245.0 - 45.0 * s) / 255.0;
    } else if (u_t < 0.66) {
        let s = (u_t - 0.33) / 0.33;
        return vec3<f32>(45.0 + 205.0 * s, 235.0 - 30.0 * s, 200.0 - 165.0 * s) / 255.0;
    }
    let s = (u_t - 0.66) / 0.34;
    return vec3<f32>(250.0, 205.0 - 145.0 * s, 35.0 + 25.0 * s) / 255.0;
}

fn shade_surface(p: vec3<f32>, fwd: vec3<f32>, ldir: vec3<f32>, base_rgb: vec3<f32>, spec_s: f32) -> vec3<f32> {
    let h = u.vol_size_mm.w;
    let gx = sample_norm(p + vec3<f32>(h, 0.0, 0.0)) - sample_norm(p - vec3<f32>(h, 0.0, 0.0));
    let gy = sample_norm(p + vec3<f32>(0.0, h, 0.0)) - sample_norm(p - vec3<f32>(0.0, h, 0.0));
    let gz = sample_norm(p + vec3<f32>(0.0, 0.0, h)) - sample_norm(p - vec3<f32>(0.0, 0.0, h));
    var n = -vec3<f32>(gx, gy, gz);
    let gn = max(length(n), 1e-5);
    n = n / gn;
    if (dot(n, fwd) > 0.0) {
        n = -n;
    }
    let ndl = max(dot(n, ldir), 0.0);
    let hv = normalize(ldir - fwd);
    let ndh = max(dot(n, hv), 0.0);
    let spec = pow(ndh, 24.0) * spec_s;
    let shade = 0.22 + 0.78 * ndl;
    return clamp(base_rgb * shade + vec3<f32>(spec), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let bg = vec3<f32>(12.0 / 255.0, 14.0 / 255.0, 19.0 / 255.0);
    let fwd = normalize(u.fwd.xyz);
    let right = u.right.xyz;
    let up = u.up.xyz;
    let half_span = u.cam_target.w;
    let aspect = u.fwd.w;
    let radius = u.right.w;
    let step_mm = u.up.w;
    let bmax = u.vol_size_mm.xyz;

    let cu = (in.uv.x * 2.0 - 1.0) * half_span * aspect;
    let cv = (1.0 - in.uv.y * 2.0) * half_span;
    let ro = u.cam_target.xyz - fwd * (radius * 1.6) + right * cu + up * cv;

    let cmin = u.clip_min.xyz * bmax;
    let cmax = u.clip_max.xyz * bmax;
    let hit = inv_aabb(ro, fwd, cmin, cmax);
    if (hit.y <= hit.x) {
        return vec4<f32>(bg, 1.0);
    }

    let ldir = normalize(-fwd + right * 0.35 + up * 0.45);
    let mode = i32(round(u.hu_info.w));
    let min_hu = u.hu_info.x;
    let range_hu = max(u.hu_info.y, 1.0);
    let thr_off = u.hu_info.z;

    // Iso-surface modes: 0 = Bone3D, 1 = DentalEnamel, 4 = SoftTissue, 6 = BoneDensity
    if (mode == 0 || mode == 1 || mode == 4 || mode == 6) {
        var thr = u.thresholds.x;
        var base_rgb = vec3<f32>(234.0, 224.0, 202.0) / 255.0;
        var spec_s = 0.14;
        if (mode == 1) {
            thr = u.thresholds.y;
            base_rgb = vec3<f32>(242.0, 246.0, 252.0) / 255.0;
            spec_s = 0.28;
        } else if (mode == 4) {
            thr = u.thresholds.z;
            base_rgb = vec3<f32>(218.0, 178.0, 152.0) / 255.0;
            spec_s = 0.08;
        } else if (mode == 6) {
            thr = u.thresholds.z + (180.0 / range_hu);
            spec_s = 0.16;
        }

        var t = hit.x;
        for (var i = 0; i < 600; i = i + 1) {
            if (t > hit.y) {
                break;
            }
            let p = ro + fwd * t;
            let v = sample_norm(p);
            if (v >= thr) {
                // 4-step sub-voxel bisection removes stair-stepping at native GPU resolution
                var lo = max(t - step_mm, hit.x);
                var hi = t;
                for (var b = 0; b < 4; b = b + 1) {
                    let mid = 0.5 * (lo + hi);
                    if (sample_norm(ro + fwd * mid) >= thr) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let hp = ro + fwd * hi;
                let hv_val = sample_norm(hp);
                var rgb = base_rgb;
                var sp = spec_s;
                if (mode == 6) {
                    let t_d = (hv_val - thr) / max(u.thresholds.y - thr, 1e-4);
                    rgb = density_heatmap_rgb(t_d);
                } else if (mode == 0 && hv_val >= u.thresholds.y) {
                    rgb = vec3<f32>(248.0, 250.0, 255.0) / 255.0;
                    sp = 0.26;
                }
                let lit = shade_surface(hp, fwd, ldir, rgb, sp);
                return vec4<f32>(lit, 1.0);
            }
            t = t + step_mm;
        }
        return vec4<f32>(bg, 1.0);
    }

    // 2 = MIP (Maximum Intensity Projection)
    if (mode == 2) {
        var max_v = 0.0;
        var t = hit.x;
        for (var i = 0; i < 600; i = i + 1) {
            if (t > hit.y) {
                break;
            }
            max_v = max(max_v, sample_norm(ro + fwd * t));
            t = t + step_mm;
        }
        let max_hu = min_hu + max_v * range_hu;
        let g = clamp((max_hu - ((800.0 + thr_off) - 1300.0)) / 2600.0, 0.0, 1.0);
        return vec4<f32>(g, g, g, 1.0);
    }

    // 3 = XRaySum (Radiographic ray-sum)
    if (mode == 3) {
        var acc = 0.0;
        var cnt = 0.0;
        var t = hit.x;
        for (var i = 0; i < 600; i = i + 1) {
            if (t > hit.y) {
                break;
            }
            acc = acc + sample_norm(ro + fwd * t);
            cnt = cnt + 1.0;
            t = t + step_mm;
        }
        let g = select(0.0, clamp(acc / (cnt * 0.42), 0.0, 1.0), cnt > 0.0);
        return vec4<f32>(g, g, g, 1.0);
    }

    // 5 = Airway
    var entered = false;
    var air_acc = 0.0;
    let body_thr = u.thresholds.z + (120.0 / range_hu);
    let air_thr = u.thresholds.w;
    var t = hit.x;
    for (var i = 0; i < 600; i = i + 1) {
        if (t > hit.y) {
            break;
        }
        let v = sample_norm(ro + fwd * t);
        if (v > body_thr) {
            entered = true;
        } else if (entered && v < air_thr) {
            air_acc = air_acc + 0.04;
            if (air_acc >= 0.95) {
                break;
            }
        }
        t = t + step_mm;
    }
    if (air_acc > 0.01) {
        let a = clamp(air_acc, 0.0, 1.0);
        return vec4<f32>(bg + vec3<f32>(44.0 / 255.0, 188.0 / 255.0, 232.0 / 255.0) * a, 1.0);
    }
    return vec4<f32>(bg, 1.0);
}
