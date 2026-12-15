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
/// Fog density in the clip shader. `w` of [`sky_fog`].
pub const FOG_DENSITY: f32 = 0.0008;

/// Elevation 1 is zenith and elevation 0 is the horizon. Components are display sRGB.
pub fn sky_rgba(elevation: f32) -> [f32; 4] {
    let t = elevation.clamp(0.0, 1.0);
    [
        HORIZON[0] + (ZENITH[0] - HORIZON[0]) * t,
        HORIZON[1] + (ZENITH[1] - HORIZON[1]) * t,
        HORIZON[2] + (ZENITH[2] - HORIZON[2]) * t,
        1.0,
    ]
}

/// Horizon rgb in linear space, density in `w`. The framebuffer encodes this back to [`sky_rgba`].
pub fn sky_fog() -> Vec4 {
    let [red, green, blue, _] = sky_rgba(0.0);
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

pub fn sky_cubemap_image() -> Image {
    let mut rgba = Vec::with_capacity((FACE * FACE * 6 * 4) as usize);
    for face in 0..6 {
        for y in 0..FACE {
            for x in 0..FACE {
                let dir = cubemap_direction(face, x, y, FACE);
                let elevation = (-dir.z).clamp(0.0, 1.0);
                let color = sky_rgba(elevation);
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
}
