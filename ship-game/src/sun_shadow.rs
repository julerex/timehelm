//! Deck shadows from higher hulls, rasterized on the CPU.
//!
//! One 256² layer per deck. The clip shader samples it. Bevy shadow maps stay off.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};
use sim::{
    deck_hull, point_in_polygon, DeckHull, DECK_COUNT, DECK_HEIGHT_M, SHIP_BEAM_M, SHIP_LENGTH_M,
};

const SHADOW_SIZE: u32 = 256;
const IN_SHADOW: f32 = 0.45;
const PAD_M: f32 = 8.0;

pub struct ShadowField {
    pub image: Image,
    pub domain: Vec4,
}

/// `.xy` is the grid origin. `.z` is the square span. `.w` is the deck height.
pub fn shadow_field(to_sun: Vec3) -> ShadowField {
    let hulls: Vec<DeckHull> = (0..DECK_COUNT).map(deck_hull).collect();
    let span = grid_span(to_sun);
    let min = Vec2::new(-shadow_reach(to_sun), -shadow_reach(to_sun));
    ShadowField {
        image: rasterize(&hulls, to_sun, min, span),
        domain: Vec4::new(min.x, min.y, span, DECK_HEIGHT_M),
    }
}

/// 0.45 when a higher deck covers the point, otherwise 1.
pub fn occlusion_at(
    point_xy: Vec2,
    deck_index: usize,
    hulls: &[DeckHull],
    deck_height_m: f32,
    to_sun: Vec3,
) -> f32 {
    if to_sun.z <= 1e-3 || deck_index >= hulls.len() {
        return 1.0;
    }
    let slope = to_sun.xy() / to_sun.z;
    for (upper, hull) in hulls.iter().enumerate().skip(deck_index + 1) {
        let height_delta = (upper - deck_index) as f32 * deck_height_m;
        if covers(hull, point_xy + slope * height_delta) {
            return IN_SHADOW;
        }
    }
    1.0
}

fn covers(hull: &DeckHull, point: Vec2) -> bool {
    let inside = hull
        .outlines
        .iter()
        .any(|outline| point_in_polygon(point, outline));
    inside && hull.holes.iter().all(|hole| !point_in_polygon(point, hole))
}

fn shadow_reach(to_sun: Vec3) -> f32 {
    if to_sun.z <= 1e-3 {
        return PAD_M;
    }
    to_sun.xy().length() / to_sun.z * (DECK_COUNT as f32) * DECK_HEIGHT_M + PAD_M
}

fn grid_span(to_sun: Vec3) -> f32 {
    let reach = shadow_reach(to_sun);
    (SHIP_LENGTH_M + reach).max(SHIP_BEAM_M + reach) + reach
}

fn rasterize(hulls: &[DeckHull], to_sun: Vec3, min: Vec2, span: f32) -> Image {
    let layers = hulls.len().max(1) as u32;
    let texels = (SHADOW_SIZE * SHADOW_SIZE * layers) as usize;
    let mut rgba = vec![255u8; texels * 4];
    let boxes: Vec<Option<(Vec2, Vec2)>> = hulls.iter().map(bounds).collect();
    let slope = if to_sun.z <= 1e-3 {
        Vec2::ZERO
    } else {
        to_sun.xy() / to_sun.z
    };
    for deck in 0..hulls.len() {
        let Some((low, high)) = shadow_texel_span(deck, &boxes, slope, min, span) else {
            continue;
        };
        let layer = deck * (SHADOW_SIZE * SHADOW_SIZE) as usize;
        for y in low.y..=high.y {
            let world_y = min.y + ((y as f32 + 0.5) / SHADOW_SIZE as f32) * span;
            for x in low.x..=high.x {
                let world_x = min.x + ((x as f32 + 0.5) / SHADOW_SIZE as f32) * span;
                let shade = occlusion_at(
                    Vec2::new(world_x, world_y),
                    deck,
                    hulls,
                    DECK_HEIGHT_M,
                    to_sun,
                );
                if shade == 1.0 {
                    continue;
                }
                let byte = (shade * 255.0).round() as u8;
                let i = (layer + (y * SHADOW_SIZE + x) as usize) * 4;
                rgba[i] = byte;
                rgba[i + 1] = byte;
                rgba[i + 2] = byte;
            }
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: SHADOW_SIZE,
            height: SHADOW_SIZE,
            depth_or_array_layers: layers,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    image
}

fn shadow_texel_span(
    deck: usize,
    boxes: &[Option<(Vec2, Vec2)>],
    slope: Vec2,
    min: Vec2,
    span: f32,
) -> Option<(UVec2, UVec2)> {
    let mut low = Vec2::splat(f32::MAX);
    let mut high = Vec2::splat(f32::MIN);
    let mut any = false;
    for (upper, bounds) in boxes.iter().enumerate().skip(deck + 1) {
        let Some((bmin, bmax)) = bounds else {
            continue;
        };
        let shift = slope * ((upper - deck) as f32 * DECK_HEIGHT_M);
        low = low.min(*bmin - shift);
        high = high.max(*bmax - shift);
        any = true;
    }
    if !any {
        return None;
    }
    let texel = |world: f32, origin: f32, round_up: bool| {
        let t = (world - origin) / span * SHADOW_SIZE as f32;
        let t = if round_up { t.ceil() } else { t.floor() };
        t as i32
    };
    let x0 = texel(low.x, min.x, false).clamp(0, SHADOW_SIZE as i32 - 1) as u32;
    let y0 = texel(low.y, min.y, false).clamp(0, SHADOW_SIZE as i32 - 1) as u32;
    let x1 = texel(high.x, min.x, true).clamp(0, SHADOW_SIZE as i32 - 1) as u32;
    let y1 = texel(high.y, min.y, true).clamp(0, SHADOW_SIZE as i32 - 1) as u32;
    Some((
        UVec2::new(x0.min(x1), y0.min(y1)),
        UVec2::new(x0.max(x1), y0.max(y1)),
    ))
}

fn bounds(hull: &DeckHull) -> Option<(Vec2, Vec2)> {
    let mut min = Vec2::splat(f32::MAX);
    let mut max = Vec2::splat(f32::MIN);
    let mut any = false;
    for ring in hull.outlines.iter() {
        for point in ring {
            any = true;
            min = min.min(*point);
            max = max.max(*point);
        }
    }
    any.then_some((min, max))
}

/// Deck layer for a world height. The clip shader uses the same rule.
/// Deck n occupies `[n * deck_height, (n + 1) * deck_height)`.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the clip shader repeats this layer rule; the test locks the tall-prop boundary"
    )
)]
pub fn shadow_layer(z: f32, deck_height_m: f32) -> i32 {
    (z / deck_height_m).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: f32, y0: f32, x1: f32, y1: f32) -> DeckHull {
        DeckHull {
            outlines: vec![vec![
                Vec2::new(x0, y0),
                Vec2::new(x1, y0),
                Vec2::new(x1, y1),
                Vec2::new(x0, y1),
            ]],
            holes: Vec::new(),
        }
    }

    #[test]
    fn open_deck_is_lit_and_covered_deck_is_dark() {
        let lower = square(60.0, 60.0, 180.0, 180.0);
        let upper = square(100.0, 100.0, 140.0, 140.0);
        let hulls = [lower, upper];
        let to_sun = Vec3::new(0.6, 0.0, 0.8).normalize();
        assert!(occlusion_at(Vec2::new(120.0, 120.0), 0, &hulls, 3.0, to_sun) <= IN_SHADOW);
        let up_sun = Vec2::new(140.0, 120.0) + to_sun.xy().normalize() * 30.0;
        assert_eq!(occlusion_at(up_sun, 0, &hulls, 3.0, to_sun), 1.0);
    }

    #[test]
    fn shadow_grid_has_one_layer_per_deck() {
        let field = shadow_field(Vec3::new(0.4, 0.2, 0.7).normalize());
        assert_eq!(field.image.width(), SHADOW_SIZE);
        assert_eq!(field.image.height(), SHADOW_SIZE);
        assert_eq!(
            field.image.texture_descriptor.size.depth_or_array_layers,
            DECK_COUNT as u32
        );
        assert!(field.domain.z > SHIP_LENGTH_M);
        assert!(field.domain.w > 0.0);
    }

    #[test]
    fn tall_prop_stays_on_its_deck() {
        assert_eq!(shadow_layer(2.87, DECK_HEIGHT_M), 0);
        assert_eq!(shadow_layer(DECK_HEIGHT_M, DECK_HEIGHT_M), 1);
    }
}
