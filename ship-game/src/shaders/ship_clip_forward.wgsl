#import bevy_pbr::forward_io::VertexOutput

// Daylight for decks and bulkheads. `sun.xyz` points at the directional light,
// `eye.xyz` is the camera. Vertical faces get a tight specular lobe; deck tops stay matte.
struct ShipClipMaterial {
    clip_data: vec4<f32>,
    sun: vec4<f32>,
    eye: vec4<f32>,
    // Eight lamps. xyz is the position in metres, w is the radius. w <= 0 is unused.
    // Same count as LAMP_LIMIT in lamps.rs.
    lamps: array<vec4<f32>, 8>,
    // Target beacon. xyz is the position in metres, w is the radius. w <= 0 is off.
    beacon: vec4<f32>,
    // xyz is the horizon colour from sky_rgba(0), in linear space. w is fog density.
    fog: vec4<f32>,
    // xy is the hull in metres. zw is the deck-paint tile in metres.
    plan_size: vec4<f32>,
    // xy is the shadow-grid origin. z is its span. w is the deck height.
    shadow_domain: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> material: ShipClipMaterial;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var deck_tex: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(2) var deck_samp: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(3) var shadow_tex: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(4) var shadow_samp: sampler;

fn safe_normalize(v: vec3<f32>) -> vec3<f32> {
    let len2 = dot(v, v);
    if (len2 < 1e-8) {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return v * inverseSqrt(len2);
}

// Same cubic as `one_lamp` in lamps.rs. 1 at the lamp, under 0.05 at 20 m for a 6 m radius.
fn lamp_gain(world_pos: vec3<f32>) -> f32 {
    var gain = 0.0;
    for (var i = 0u; i < 8u; i = i + 1u) {
        let lamp = material.lamps[i];
        if (lamp.w > 0.0) {
            let q = length(world_pos - lamp.xyz) / lamp.w;
            gain = gain + 1.0 / (1.0 + q * q * q);
        }
    }
    return gain;
}

fn beacon_gain(world_pos: vec3<f32>) -> f32 {
    let beacon = material.beacon;
    if (beacon.w <= 0.0) {
        return 0.0;
    }
    let q = length(world_pos - beacon.xyz) / beacon.w;
    return 1.0 / (1.0 + q * q * q);
}

// Same thresholds as `deck_pattern_weight` in deck_geometry.rs.
fn deck_pattern_weight(normal_z: f32) -> f32 {
    if (normal_z <= 0.45) {
        return 0.0;
    }
    if (normal_z >= 0.85) {
        return 1.0;
    }
    return (normal_z - 0.45) / 0.40;
}

fn deck_shade(world_pos: vec3<f32>, normal_z: f32) -> f32 {
    if (normal_z <= 0.85) {
        return 1.0;
    }
    let uv = (world_pos.xy - material.shadow_domain.xy) / material.shadow_domain.z;
    // Deck n starts at n * deck height. A bias toward the next deck puts a tall
    // prop, such as the waste stack at 2.87 m, onto the deck above.
    let deck = i32(floor(world_pos.z / material.shadow_domain.w));
    // WGSL clamp requires one numeric type. textureNumLayers is u32, so keep the
    // layer bounds in i32 with the deck index.
    let last_layer = i32(textureNumLayers(shadow_tex)) - 1;
    let layer = u32(clamp(deck, 0, last_layer));
    return textureSample(shadow_tex, shadow_samp, uv, layer).r;
}

fn daylight(albedo: vec3<f32>, world_pos: vec3<f32>, world_normal: vec3<f32>) -> vec3<f32> {
    let n = safe_normalize(world_normal);
    let to_sun = safe_normalize(material.sun.xyz);
    let ndotl = clamp(dot(n, to_sun), 0.0, 1.0);
    // `sun.w` is the noon diffuse gain times Florida daylight, so night drops both terms.
    let day = clamp(material.sun.w / 1.15, 0.0, 1.0);
    // Sky fill from above, a little sea bounce from below.
    let sky = mix(
        vec3<f32>(0.12, 0.11, 0.10),
        vec3<f32>(0.38, 0.44, 0.52),
        clamp(n.z * 0.5 + 0.5, 0.0, 1.0),
    ) * day;
    let sun_rgb = vec3<f32>(1.0, 0.96, 0.88) * material.sun.w;
    var color = albedo * (sky + sun_rgb * ndotl);

    let to_eye = material.eye.xyz - world_pos;
    let view = safe_normalize(to_eye);
    let half_dir = safe_normalize(to_sun + view);
    // Painted steel on walls and hull skirts. Floor coverings stay diffuse.
    let vertical = 1.0 - abs(n.z);
    let gloss = pow(clamp(dot(n, half_dir), 0.0, 1.0), mix(16.0, 72.0, vertical));
    color = color + sun_rgb * gloss * vertical * material.eye.w;
    color = color * deck_shade(world_pos, n.z);
    color = color + albedo * vec3<f32>(1.0, 0.78, 0.45) * lamp_gain(world_pos);
    color = color + vec3<f32>(3.2, 0.05, 0.02) * beacon_gain(world_pos);
    let distance_to_eye = length(material.eye.xyz - world_pos);
    let fog_mix = 1.0 - exp(-material.fog.w * distance_to_eye);
    return mix(color, material.fog.rgb, fog_mix);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Discard, rather than fading alpha, so the opaque pipeline can write depth.
    // Blend left every wall, door, and floor unsorted and able to punch through.
    if (in.world_position.z > material.clip_data.x) {
        discard;
    }
    // Hull size in xy, paint tile in zw. Dividing by the hull and multiplying by hull/tile
    // repeats the planks in world metres.
    let uv = in.world_position.xy / material.plan_size.xy * (material.plan_size.xy / material.plan_size.zw);
    let pat = textureSample(deck_tex, deck_samp, uv).rgb;
    let weight = deck_pattern_weight(in.world_normal.z);
#ifdef VERTEX_COLORS
    let flat = in.color.rgb;
#else
    let flat = vec3<f32>(1.0, 1.0, 1.0);
#endif
    let albedo = mix(flat, flat * pat, weight);
    return vec4<f32>(daylight(albedo, in.world_position.xyz, in.world_normal), 1.0);
}
