//! Balcony panes on the port and starboard edges of decks 5 through 14.
//!
//! Bow, stern, short edges, and the Central Park opening stay open.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{Material, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use sim::{DECK_HEIGHT_M, PARK_X0, PARK_X1, PARK_Y0, PARK_Y1};

use crate::sky::sky_rgba_lit;

const GLASS_SHADER: &str = concat!(
    "embedded://",
    env!("CARGO_CRATE_NAME"),
    "/shaders/glass.wgsl"
);
const PANE_Z0: f32 = 0.9;
const PANE_Z1: f32 = 2.2;
/// White outer band in `spawn_hull`. The pane sits just outside that face.
const SHELL_BAND_M: f32 = 0.55;
/// Gap past the shell so the pane does not z-fight the bulwark.
const CLEARANCE_M: f32 = 0.05;
const OUTBOARD_M: f32 = SHELL_BAND_M + CLEARANCE_M;
const MIN_EDGE_M: f32 = 4.0;
/// Both ends must sit on the outline's outboard rail. The bow flare and the
/// stern quarters leave that rail, so a mostly-forward edge is not a side.
const RAIL_TOL_M: f32 = 0.05;
/// Low enough that the bulkhead behind the pane still darkens the pixel.
const GLASS_ALPHA: f32 = 0.42;

pub struct Span {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub z0: f32,
    pub z1: f32,
    outward: [f32; 2],
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct GlassMaterial {
    /// Linear horizon from [`sky_rgba`].
    #[uniform(0)]
    pub horizon: Vec4,
    /// Linear zenith from [`sky_rgba`].
    #[uniform(0)]
    pub zenith: Vec4,
    /// `.xyz` camera position.
    #[uniform(0)]
    pub eye: Vec4,
    /// `.x` is the deck cut. Panes above it drop out with the hull.
    #[uniform(0)]
    pub clip: Vec4,
}

impl Material for GlassMaterial {
    fn fragment_shader() -> ShaderRef {
        GLASS_SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
}

pub struct GlassPlugin;

impl Plugin for GlassPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<GlassMaterial>::default());
    }
}

#[derive(Resource, Clone)]
pub struct SharedGlassMaterial(pub Handle<GlassMaterial>);

pub fn glass_material(daylight: f32) -> GlassMaterial {
    GlassMaterial {
        horizon: linear_sky(0.0, daylight),
        zenith: linear_sky(1.0, daylight),
        eye: Vec4::ZERO,
        clip: Vec4::new(glass_cut_z(8), 0.0, 0.0, 0.0),
    }
}

/// Same height as the hull clip. Deck `n` hides geometry above the next deck's floor.
pub fn glass_cut_z(deck: usize) -> f32 {
    (deck as f32 + 1.0) * DECK_HEIGHT_M - 0.08
}

/// Port and starboard rails only. Bow flare, stern quarters, edges under 4 m,
/// and park-hole edges are dropped. A fine bow runs mostly along X, so the
/// edge direction alone does not mark it as an end.
pub fn balcony_spans(outline: &[Vec2]) -> Vec<Span> {
    if outline.len() < 2 {
        return Vec::new();
    }
    let area = signed_area(outline);
    let mut spans = Vec::new();
    for index in 0..outline.len() {
        let a = outline[index];
        let b = outline[(index + 1) % outline.len()];
        let delta = b - a;
        let len = delta.length();
        if len < MIN_EDGE_M || !on_outboard_rail(a, b, outline) || bounds_park(a, b) {
            continue;
        }
        let outward = if area < 0.0 {
            Vec2::new(-delta.y, delta.x) / len
        } else {
            Vec2::new(delta.y, -delta.x) / len
        };
        let push = outward * OUTBOARD_M;
        let start = a + push;
        let end = b + push;
        spans.push(Span {
            start: [start.x, start.y],
            end: [end.x, end.y],
            z0: PANE_Z0,
            z1: PANE_Z1,
            outward: [outward.x, outward.y],
        });
    }
    spans
}

/// `decks` is `(floor_z, outline)` for each ring that should grow panes.
pub fn balcony_glass_mesh(decks: &[(f32, Vec<Vec2>)]) -> Option<Mesh> {
    let mut built = BuiltMesh::default();
    for (floor_z, outline) in decks {
        for span in balcony_spans(outline) {
            built.push_quad(
                [
                    [span.start[0], span.start[1], floor_z + span.z0],
                    [span.end[0], span.end[1], floor_z + span.z0],
                    [span.end[0], span.end[1], floor_z + span.z1],
                    [span.start[0], span.start[1], floor_z + span.z1],
                ],
                [span.outward[0], span.outward[1], 0.0],
            );
        }
    }
    built.into_mesh()
}

pub fn sync_glass(
    shared: Option<Res<SharedGlassMaterial>>,
    mut materials: ResMut<Assets<GlassMaterial>>,
    cameras: Query<&Transform, With<Camera3d>>,
) {
    let Some(shared) = shared else {
        return;
    };
    let Ok(camera) = cameras.single() else {
        return;
    };
    let Some(material) = materials.get_mut(&shared.0) else {
        return;
    };
    material.eye.x = camera.translation.x;
    material.eye.y = camera.translation.y;
    material.eye.z = camera.translation.z;
}

fn on_outboard_rail(a: Vec2, b: Vec2, outline: &[Vec2]) -> bool {
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for point in outline {
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    let on_rail = |point: Vec2, rail: f32| (point.y - rail).abs() <= RAIL_TOL_M;
    (on_rail(a, min_y) && on_rail(b, min_y)) || (on_rail(a, max_y) && on_rail(b, max_y))
}

fn bounds_park(a: Vec2, b: Vec2) -> bool {
    on_park_boundary(a) && on_park_boundary(b)
}

fn on_park_boundary(point: Vec2) -> bool {
    let on_x = (point.x - PARK_X0).abs() < 0.25 || (point.x - PARK_X1).abs() < 0.25;
    let on_y = (point.y - PARK_Y0).abs() < 0.25 || (point.y - PARK_Y1).abs() < 0.25;
    let inside_x = (PARK_X0 - 0.25..=PARK_X1 + 0.25).contains(&point.x);
    let inside_y = (PARK_Y0 - 0.25..=PARK_Y1 + 0.25).contains(&point.y);
    (on_x && inside_y) || (on_y && inside_x)
}

pub fn linear_sky(elevation: f32, daylight: f32) -> Vec4 {
    let [red, green, blue, alpha] = sky_rgba_lit(elevation, daylight);
    Vec4::new(
        srgb_channel_to_linear(red),
        srgb_channel_to_linear(green),
        srgb_channel_to_linear(blue),
        alpha,
    )
}

fn srgb_channel_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn signed_area(ring: &[Vec2]) -> f32 {
    let mut sum = 0.0;
    for index in 0..ring.len() {
        let next = (index + 1) % ring.len();
        sum += ring[index].x * ring[next].y - ring[next].x * ring[index].y;
    }
    sum * 0.5
}

#[derive(Default)]
struct BuiltMesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl BuiltMesh {
    fn push_quad(&mut self, mut quad: [[f32; 3]; 4], want: [f32; 3]) {
        let normal = face_normal(quad[0], quad[1], quad[2]);
        let facing = normal[0] * want[0] + normal[1] * want[1] + normal[2] * want[2];
        let normal = if facing >= 0.0 {
            normal
        } else {
            quad = [quad[0], quad[3], quad[2], quad[1]];
            [-normal[0], -normal[1], -normal[2]]
        };
        let base = self.positions.len() as u32;
        let color = [1.0, 1.0, 1.0, GLASS_ALPHA];
        for point in quad {
            self.positions.push(point);
            self.normals.push(normal);
            self.uvs.push([0.0, 0.0]);
            self.colors.push(color);
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn into_mesh(self) -> Option<Mesh> {
        if self.indices.is_empty() {
            None
        } else {
            Some(
                Mesh::new(
                    PrimitiveTopology::TriangleList,
                    RenderAssetUsages::default(),
                )
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
                .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
                .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
                .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
                .with_inserted_indices(Indices::U32(self.indices)),
            )
        }
    }
}

fn face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let ux = b[0] - a[0];
    let uy = b[1] - a[1];
    let uz = b[2] - a[2];
    let vx = c[0] - a[0];
    let vy = c[1] - a[1];
    let vz = c[2] - a[2];
    let nx = uy * vz - uz * vy;
    let ny = uz * vx - ux * vz;
    let nz = ux * vy - uy * vx;
    let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-8);
    [nx / len, ny / len, nz / len]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balcony_spans_are_the_long_sides() {
        let outline = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(200.0, 0.0),
            Vec2::new(200.0, 40.0),
            Vec2::new(0.0, 40.0),
        ];
        let spans = balcony_spans(&outline);
        assert_eq!(spans.len(), 2);
        for span in &spans {
            assert!((span.z0 - 0.9).abs() < 1e-5);
            assert!((span.z1 - 2.2).abs() < 1e-5);
            let dx = (span.end[0] - span.start[0]).abs();
            let dy = (span.end[1] - span.start[1]).abs();
            assert!(dx > dy, "span sits on a short end");
        }
        let south = spans.iter().find(|span| span.start[1] < 20.0).unwrap();
        let north = spans.iter().find(|span| span.start[1] > 20.0).unwrap();
        assert!(south.start[1] < -SHELL_BAND_M);
        assert!(north.start[1] > 40.0 + SHELL_BAND_M);
    }

    #[test]
    fn balcony_spans_leave_the_bow_and_stern_open() {
        let outline = sim::deck_hull_polygon();
        let spans = balcony_spans(&outline);
        assert_eq!(spans.len(), 2);
        let tip_x = outline.iter().map(|point| point.x).fold(f32::MIN, f32::max);
        let stern_x = outline.iter().map(|point| point.x).fold(f32::MAX, f32::min);
        for span in &spans {
            assert!((span.start[1] - span.end[1]).abs() < 1e-3);
            let mid_x = (span.start[0] + span.end[0]) * 0.5;
            assert!(mid_x < tip_x - 40.0, "the bow tip stays open");
            assert!(mid_x > stern_x + 8.0, "the stern quarters stay open");
            assert!((span.end[0] - span.start[0]).abs() > 200.0);
        }
    }

    #[test]
    fn glass_above_the_open_deck_is_cut() {
        let lowest = glass_cut_z(0);
        assert!(5.0 * DECK_HEIGHT_M + PANE_Z0 > lowest);
        let open = glass_cut_z(8);
        let pane_top = 8.0 * DECK_HEIGHT_M + 0.22 + PANE_Z1;
        assert!(pane_top < open);
        assert!(9.0 * DECK_HEIGHT_M + PANE_Z0 > open);
    }
}
