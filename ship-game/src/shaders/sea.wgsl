#import bevy_pbr::forward_io::VertexOutput

// Own material so the sea does not wear the deck paint. `sun` matches the clip uniform.
struct SeaMaterial {
    sun: vec4<f32>,
    eye: vec4<f32>,
    // x is seconds. The pool triangles share this uniform.
    time: vec4<f32>,
    // xyz is the horizon from sky_rgba(0), linear. w is fog density.
    fog: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> material: SeaMaterial;

fn safe_normalize(v: vec3<f32>) -> vec3<f32> {
    let len2 = dot(v, v);
    if (len2 < 1e-8) {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return v * inverseSqrt(len2);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    var n = safe_normalize(in.world_normal);
    let to_sun = safe_normalize(material.sun.xyz);
    let to_eye = material.eye.xyz - in.world_position.xyz;
    let view = safe_normalize(to_eye);
    // The mesh faces up. From under the surface, flip so fresnel still sees the water.
    if (dot(n, view) < 0.0) {
        n = -n;
    }
    let ndotv = clamp(dot(n, view), 0.0, 1.0);
    let ndotl = clamp(dot(n, to_sun), 0.0, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - ndotv, 5.0);
    let deep = vec3<f32>(0.03, 0.16, 0.32);
    let shallow = vec3<f32>(0.08, 0.45, 0.62);
    let crest = clamp((in.world_position.z + 0.4) / 0.13, 0.0, 1.0);
    var water = mix(deep, shallow, crest);
#ifdef VERTEX_COLORS
    water = water * in.color.rgb;
#endif
    let half_dir = safe_normalize(to_sun + view);
    let spec = pow(clamp(dot(n, half_dir), 0.0, 1.0), 64.0);
    let sun_rgb = vec3<f32>(1.0, 0.96, 0.88) * material.sun.w;
    // The CPU slopes are a few millimetres per metre, so the glint carries the
    // sun highlight across a patch the size of the default camera.
    let glitter = sin(in.world_position.x * 1.7 + material.time.x * 1.3)
        * sin(in.world_position.y * 1.3 - material.time.x * 0.9);
    let spark = pow(clamp(glitter, 0.0, 1.0), 4.0);
    var color = mix(water, material.fog.rgb, fresnel);
    color = color + sun_rgb * (spec * 0.55 + spark * 0.16) * ndotl;
    let fog_mix = 1.0 - exp(-material.fog.w * length(to_eye));
    color = mix(color, material.fog.rgb, fog_mix);
    return vec4<f32>(color, 1.0);
}
