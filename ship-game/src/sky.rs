//! Daylight cubemap. Zenith is world +Z, the same up axis as the camera.
//!
//! The skybox shader looks up `(world_dir.x, world_dir.y, -world_dir.z)` and
//! multiplies by exposure, so the image stores sRGB bytes and the uniform fog
//! stores the matching linear horizon.

use bevy::asset::RenderAssetUsages;
use bevy::camera::Exposure;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};

const FACE: u32 = 32;
const HORIZON: [f32; 3] = [0.64, 0.74, 0.70];
const ZENITH: [f32; 3] = [0.18, 0.42, 0.96];
const NIGHT_HORIZON: [f32; 3] = [0.04, 0.06, 0.12];
const NIGHT_ZENITH: [f32; 3] = [0.01, 0.02, 0.06];
/// Fog density in the clip shader. `w` of [`sky_fog`].
pub const FOG_DENSITY: f32 = 0.0008;

/// Elevation 1 is zenith and elevation 0 is the horizon. Components are display sRGB.
#[cfg(test)]
pub fn sky_rgba(elevation: f32) -> [f32; 4] {
    sky_rgba_lit(elevation, 1.0)
}

/// `daylight` 0 is night and 1 is the noon sky.
pub fn sky_rgba_lit(elevation: f32, daylight: f32) -> [f32; 4] {
    let t = elevation.clamp(0.0, 1.0);
    let day = daylight.clamp(0.0, 1.0);
    let mix = |night: f32, noon: f32| night + (noon - night) * day;
    let horizon = [
        mix(NIGHT_HORIZON[0], HORIZON[0]),
        mix(NIGHT_HORIZON[1], HORIZON[1]),
        mix(NIGHT_HORIZON[2], HORIZON[2]),
    ];
    let zenith = [
        mix(NIGHT_ZENITH[0], ZENITH[0]),
        mix(NIGHT_ZENITH[1], ZENITH[1]),
        mix(NIGHT_ZENITH[2], ZENITH[2]),
    ];
    [
        horizon[0] + (zenith[0] - horizon[0]) * t,
        horizon[1] + (zenith[1] - horizon[1]) * t,
        horizon[2] + (zenith[2] - horizon[2]) * t,
        1.0,
    ]
}

/// Horizon rgb in linear space, density in `w`. The framebuffer encodes this back to [`sky_rgba`].
#[cfg(test)]
pub fn sky_fog() -> Vec4 {
    sky_fog_lit(1.0)
}

pub fn sky_fog_lit(daylight: f32) -> Vec4 {
    let [red, green, blue, _] = sky_rgba_lit(0.0, daylight);
    Vec4::new(
        srgb_channel_to_linear(red),
        srgb_channel_to_linear(green),
        srgb_channel_to_linear(blue),
        FOG_DENSITY,
    )
}

/// Cancels the camera's default exposure so cubemap texels land on their sRGB bytes.
pub fn skybox_brightness() -> f32 {
    1.0 / Exposure::default().exposure()
}

pub fn sky_cubemap_image_lit(daylight: f32) -> Image {
    let mut rgba = Vec::with_capacity((FACE * FACE * 6 * 4) as usize);
    for face in 0..6 {
        for y in 0..FACE {
            for x in 0..FACE {
                let dir = cubemap_direction(face, x, y, FACE);
                let elevation = (-dir.z).clamp(0.0, 1.0);
                let color = sky_rgba_lit(elevation, daylight);
                for channel in color.iter().take(3) {
                    rgba.push((channel * 255.0).round() as u8);
                }
                rgba.push(255);
            }
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: FACE,
            height: FACE,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image.sampler = ImageSampler::linear();
    image
}

/// GL cubemap face direction. `y` is the top row of the uploaded face.
fn cubemap_direction(face: usize, x: u32, y: u32, size: u32) -> Vec3 {
    let u = ((x as f32 + 0.5) / size as f32) * 2.0 - 1.0;
    let v = 1.0 - ((y as f32 + 0.5) / size as f32) * 2.0;
    let dir = match face {
        0 => Vec3::new(1.0, v, -u),
        1 => Vec3::new(-1.0, v, u),
        2 => Vec3::new(u, 1.0, -v),
        3 => Vec3::new(u, -1.0, v),
        4 => Vec3::new(u, v, 1.0),
        _ => Vec3::new(-u, v, -1.0),
    };
    dir.normalize()
}

fn srgb_channel_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_gradient_darkens_toward_zenith() {
        let zenith = sky_rgba(1.0);
        let horizon = sky_rgba(0.0);
        assert!(
            zenith[2] >= horizon[2] + 0.15,
            "zenith blue {zenith:?} should sit above horizon blue {horizon:?}"
        );
        assert!(
            horizon[0] >= zenith[0] + 0.05,
            "horizon red {horizon:?} should sit above zenith red {zenith:?}"
        );
    }

    #[test]
    fn night_sky_is_darker_than_noon() {
        let noon = sky_rgba_lit(0.5, 1.0);
        let night = sky_rgba_lit(0.5, 0.0);
        assert!(night[2] < noon[2] - 0.2, "night {night:?} noon {noon:?}");
        assert_eq!(sky_fog(), sky_fog_lit(1.0));
    }
}
