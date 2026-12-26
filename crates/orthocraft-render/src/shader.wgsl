struct Uniforms {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    base_color: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
}

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) vertex_color: vec3<f32>,
}

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_pos = u.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.world_normal = in.normal;
    out.vertex_color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
    var n = normalize(in.world_normal);
    if (!front_facing) {
        n = -n;
    }

    let v = normalize(u.camera_pos.xyz - in.world_pos);

    // Camera-anchored clinical studio lighting (works identically for Y-Up Medit & Z-Up 3Shape scans)
    let key_dir = normalize(v + vec3<f32>(0.25, 0.35, 0.25));
    let fill_dir = normalize(v + vec3<f32>(-0.45, -0.25, 0.20));
    let rim_dir = normalize(-v + vec3<f32>(0.0, 0.60, 0.40));

    let key_diff = max(dot(n, key_dir), 0.0);
    let fill_diff = max(dot(n, fill_dir), 0.0);
    let rim_diff = max(dot(n, rim_dir), 0.0);

    // Subtle specular highlight (plaster / matte dental resin)
    let half_vec = normalize(key_dir + v);
    let spec = pow(max(dot(n, half_vec), 0.0), 42.0) * 0.22;

    // Fresnel rim for silhouette clarity against dark background
    let fresnel = pow(1.0 - max(dot(n, v), 0.0), 3.0) * 0.14;

    let ambient = 0.24;
    let light = ambient + key_diff * 0.60 + fill_diff * 0.24 + rim_diff * 0.12;
    let rgb = (u.base_color.rgb * in.vertex_color) * light + vec3<f32>(spec + fresnel);

    return vec4<f32>(rgb, u.base_color.a);
}
