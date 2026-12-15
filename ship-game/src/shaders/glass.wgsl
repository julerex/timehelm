#import bevy_pbr::forward_io::VertexOutput

struct GlassMaterial {
    horizon: vec4<f32>,
    zenith: vec4<f32>,
    eye: vec4<f32>,
    // x is the deck cut. Panes above it vanish with the hull.
    clip: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> material: GlassMaterial;

fn safe_normalize(v: vec3<f32>) -> vec3<f32> {
    let len2 = dot(v, v);
    if (len2 < 1e-8) {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return v * inverseSqrt(len2);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    if (in.world_position.z > material.clip.x) {
        return vec4<f32>(0.0);
    }
    let n = safe_normalize(in.world_normal);
    let view = safe_normalize(material.eye.xyz - in.world_position.xyz);
    // A vertical pane mirrors the view angle. Sample the sky at that angle so the
    // band stays the daylight gradient from sky_rgba, including when the camera looks down.
    let reflected = reflect(-view, n);
    let elevation = clamp(abs(reflected.z), 0.0, 1.0);
    let sky = mix(material.horizon.rgb, material.zenith.rgb, elevation);
    return vec4<f32>(sky, 0.42);
}
