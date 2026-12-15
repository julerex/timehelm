//! Extruded room floors and the deck-plan texture sampled by the clip shader.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sim::{
    point_on_deck, DRAFT_M, INNER_BOTTOM_M, LONGITUDINAL_CUT_M, SHIP_BEAM_M, SHIP_LENGTH_M,
    TRANSVERSE_CUTS_M,
};

/// Caps + skirt walls for a simple XY polygon extruded along **local Z** (thickness centred on z = 0).
/// `length_m` / `beam_m` scale UVs for polygon vertices (`x` along ship, `y` across beam).
pub fn extruded_polygon_deck_mesh(
    poly: &[Vec2],
    holes: &[Vec<Vec2>],
    thickness_m: f32,
    length_m: f32,
    beam_m: f32,
) -> Mesh {
    let n = poly.len();
    let half_z = thickness_m * 0.5;
    let uv_xy = |x: f32, y: f32| [x / length_m, y / beam_m];

    if n < 3 {
        return Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
    }

    let mut verts: Vec<Vec2> = poly.to_vec();
    let mut hole_starts = Vec::new();
    for hole in holes {
        if hole.len() < 3 {
            continue;
        }
        hole_starts.push(verts.len());
        verts.extend_from_slice(hole);
    }
    let flat: Vec<f64> = verts
        .iter()
        .flat_map(|p| [p.x as f64, p.y as f64])
        .collect();
    let Ok(idx_top) = earcutr::earcut(&flat, &hole_starts, 2) else {
        return Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
    };

    let mut positions = Vec::<[f32; 3]>::new();
    let mut normals = Vec::<[f32; 3]>::new();
    let mut uvs = Vec::<[f32; 2]>::new();
    let white: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    let mut colors = Vec::<[f32; 4]>::new();

    for p in &verts {
        positions.push([p.x, p.y, half_z]);
        normals.push([0.0, 0.0, 1.0]);
        uvs.push(uv_xy(p.x, p.y));
        colors.push(white);
    }
    let bot_base = positions.len() as u32;
    for p in &verts {
        positions.push([p.x, p.y, -half_z]);
        normals.push([0.0, 0.0, -1.0]);
        uvs.push(uv_xy(p.x, p.y));
        colors.push(white);
    }

    let mut indices: Vec<u32> = Vec::new();
    for t in idx_top.chunks(3) {
        indices.extend_from_slice(&[t[0] as u32, t[1] as u32, t[2] as u32]);
    }
    for t in idx_top.chunks(3) {
        indices.extend_from_slice(&[
            bot_base + t[2] as u32,
            bot_base + t[1] as u32,
            bot_base + t[0] as u32,
        ]);
    }

    for i in 0..n {
        let j = (i + 1) % n;
        let pi = poly[i];
        let pj = poly[j];
        let ex = pj.x - pi.x;
        let ey = pj.y - pi.y;
        let el = (ex * ex + ey * ey).sqrt().max(1e-6);
        let nx = ey / el;
        let ny = -ex / el;
        let base = positions.len() as u32;
        let um = uv_xy((pi.x + pj.x) * 0.5, (pi.y + pj.y) * 0.5);
        positions.push([pi.x, pi.y, half_z]);
        positions.push([pj.x, pj.y, half_z]);
        positions.push([pj.x, pj.y, -half_z]);
        positions.push([pi.x, pi.y, -half_z]);
        for _ in 0..4 {
            normals.push([nx, ny, 0.0]);
            uvs.push(um);
            colors.push(white);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// Deck paint sampled in world space. One texel is [`DECK_TEXEL_M`] metres.
/// A light/dark pair is 8 texels, 0.08 m, under the 0.4 m plank cap.
pub const DECK_TEXEL_M: f32 = 0.01;
const DECK_TEXTURE_SIZE: u32 = 512;

/// Weight of the deck paint. 0 on walls (`normal_z` below 0.45), 1 on floors (above 0.85).
/// The clip shader uses the same thresholds. This function locks them for tests.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the clip shader applies this weight; tests lock the thresholds"
    )
)]
pub fn deck_pattern_weight(normal_z: f32) -> f32 {
    const WALL: f32 = 0.45;
    const FLOOR: f32 = 0.85;
    if normal_z <= WALL {
        0.0
    } else if normal_z >= FLOOR {
        1.0
    } else {
        (normal_z - WALL) / (FLOOR - WALL)
    }
}

/// Fine deck planks. The sampler is linear so the seams filter; crew glTFs stay on the default nearest sampler.
pub fn procedural_deck_plan_texture_image() -> Image {
    let w = DECK_TEXTURE_SIZE;
    let h = DECK_TEXTURE_SIZE;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let plank = (x / 4) % 2 == 0;
            let seam = x % 4 == 0 || y % 24 == 0;
            let tint = if seam {
                [168u8, 160, 148, 255]
            } else if plank {
                [228, 220, 206, 255]
            } else {
                [206, 196, 180, 255]
            };
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&tint);
        }
    }
    let mut image = Image::new_fill(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::Descriptor({
        let mut descriptor = ImageSamplerDescriptor::linear();
        descriptor.address_mode_u = ImageAddressMode::Repeat;
        descriptor.address_mode_v = ImageAddressMode::Repeat;
        descriptor
    });
    image
}

/// `.xy` is the hull in metres. `.zw` is the paint tile, so a plank stays under 0.4 m.
pub fn deck_plan_size(length_m: f32, beam_m: f32) -> Vec4 {
    let tile = DECK_TEXTURE_SIZE as f32 * DECK_TEXEL_M;
    Vec4::new(length_m, beam_m, tile, tile)
}

const HULL_PLATE_COLOR: [f32; 4] = [0.56, 0.63, 0.70, 1.0];
/// Half-thickness of [`ship_hull_plate`]. Local Z runs from `-half` to `+half`.
pub const HULL_PLATE_HALF_THICKNESS_M: f32 = 0.09;

/// Deck plate for one hull outline. Holes are left open. Local Z is centred on 0.
pub fn ship_hull_plate(outline: &[[f32; 2]], holes: &[Vec<[f32; 2]>]) -> Option<Mesh> {
    if outline.len() < 3 {
        return None;
    }
    let mut flat = Vec::new();
    let mut verts = Vec::new();
    for point in outline {
        flat.push(f64::from(point[0]));
        flat.push(f64::from(point[1]));
        verts.push(*point);
    }
    let mut hole_starts = Vec::new();
    for hole in holes {
        if hole.len() < 3 {
            continue;
        }
        hole_starts.push(verts.len());
        for point in hole {
            flat.push(f64::from(point[0]));
            flat.push(f64::from(point[1]));
            verts.push(*point);
        }
    }
    let Ok(tris) = earcutr::earcut(&flat, &hole_starts, 2) else {
        return None;
    };
    if tris.len() < 3 {
        return None;
    }
    let half = HULL_PLATE_HALF_THICKNESS_M;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut colors = Vec::new();
    for point in &verts {
        positions.push([point[0], point[1], half]);
        normals.push([0.0, 0.0, 1.0]);
        uvs.push([0.0, 0.0]);
        colors.push(HULL_PLATE_COLOR);
    }
    let bottom = positions.len() as u32;
    for point in &verts {
        positions.push([point[0], point[1], -half]);
        normals.push([0.0, 0.0, -1.0]);
        uvs.push([0.0, 0.0]);
        colors.push(HULL_PLATE_COLOR);
    }
    let reverse = signed_area(outline) < 0.0;
    let mut indices = Vec::new();
    for tri in tris.chunks(3) {
        let (a, b, c) = if reverse {
            (tri[0] as u32, tri[2] as u32, tri[1] as u32)
        } else {
            (tri[0] as u32, tri[1] as u32, tri[2] as u32)
        };
        indices.extend_from_slice(&[a, b, c]);
        indices.extend_from_slice(&[bottom + a, bottom + c, bottom + b]);
    }
    Some(mesh_from(positions, normals, uvs, colors, indices))
}

const KEEL_COLOR: [f32; 4] = [0.10, 0.10, 0.12, 1.0];
const TANK_TOP_COLOR: [f32; 4] = [0.62, 0.66, 0.70, 1.0];
const WATERLINE_COLOR: [f32; 4] = [0.12, 0.45, 0.82, 1.0];

/// Keel, tank top, and loaded waterline, as side stripes outside the widest beam.
/// Viewer Z is the tank top. The keel is `INNER_BOTTOM_M` below that, and the
/// waterline is the draught above the keel.
/// A-60 bulkhead lines on the deck plate. Segments that leave the hull or cross an opening are omitted.
pub fn zone_cut_mesh(deck: usize) -> Option<Mesh> {
    let mut mesh = BuiltMesh::default();
    let color = [0.45, 0.08, 0.06, 1.0];
    for cut in TRANSVERSE_CUTS_M {
        paint_cut(&mut mesh, deck, cut, true, 0.0, SHIP_BEAM_M, color);
    }
    paint_cut(
        &mut mesh,
        deck,
        LONGITUDINAL_CUT_M,
        false,
        0.0,
        SHIP_LENGTH_M,
        color,
    );
    mesh.into_mesh()
}

fn paint_cut(
    mesh: &mut BuiltMesh,
    deck: usize,
    fixed: f32,
    across: bool,
    start: f32,
    end: f32,
    color: [f32; 4],
) {
    const STEP: f32 = 0.5;
    const HALF: f32 = 0.18;
    let mut cursor = start;
    let mut run_start: Option<f32> = None;
    while cursor <= end + 0.001 {
        let point = if across {
            Vec2::new(fixed, cursor)
        } else {
            Vec2::new(cursor, fixed)
        };
        match (point_on_deck(deck, point), run_start) {
            (true, None) => run_start = Some(cursor),
            (false, Some(from)) => {
                push_cut(mesh, across, fixed, from, cursor - STEP, HALF, color);
                run_start = None;
            }
            (true, Some(_)) | (false, None) => {}
        }
        cursor += STEP;
    }
    if let Some(from) = run_start {
        push_cut(mesh, across, fixed, from, end, HALF, color);
    }
}

fn push_cut(
    mesh: &mut BuiltMesh,
    across: bool,
    fixed: f32,
    from: f32,
    to: f32,
    half: f32,
    color: [f32; 4],
) {
    if to - from < 0.2 {
        return;
    }
    if across {
        push_box(
            mesh,
            [fixed - half, from, 0.02],
            [fixed + half, to, 0.1],
            color,
        );
    } else {
        push_box(
            mesh,
            [from, fixed - half, 0.02],
            [to, fixed + half, 0.1],
            color,
        );
    }
}

pub fn draft_marks_mesh() -> Option<Mesh> {
    let mut mesh = BuiltMesh::default();
    let marks = [
        (-INNER_BOTTOM_M, KEEL_COLOR),
        (-0.16, TANK_TOP_COLOR),
        (DRAFT_M - INNER_BOTTOM_M, WATERLINE_COLOR),
    ];
    let rails = [(-1.15, -0.35), (SHIP_BEAM_M + 0.35, SHIP_BEAM_M + 1.15)];
    for (z, color) in marks {
        for (y0, y1) in rails {
            push_box(
                &mut mesh,
                [4.0, y0, z - 0.08],
                [SHIP_LENGTH_M - 4.0, y1, z + 0.08],
                color,
            );
        }
    }
    mesh.into_mesh()
}

fn push_box(mesh: &mut BuiltMesh, min: [f32; 3], max: [f32; 3], color: [f32; 4]) {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    let faces = [
        (
            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
            [0.0, 0.0, 1.0],
        ),
        (
            [[x0, y1, z0], [x1, y1, z0], [x1, y0, z0], [x0, y0, z0]],
            [0.0, 0.0, -1.0],
        ),
        (
            [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
            [-1.0, 0.0, 0.0],
        ),
        (
            [[x1, y1, z0], [x1, y1, z1], [x1, y0, z1], [x1, y0, z0]],
            [1.0, 0.0, 0.0],
        ),
        (
            [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
            [0.0, -1.0, 0.0],
        ),
        (
            [[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]],
            [0.0, 1.0, 0.0],
        ),
    ];
    for (quad, normal) in faces {
        mesh.push_quad(quad, normal, color);
    }
}

/// Vertical shell around a ring. The band sits outside the polygon, from `z0` to `z1`.
pub fn ship_bulwark_mesh(
    rings: &[Vec<[f32; 2]>],
    z0: f32,
    z1: f32,
    thickness: f32,
    color: [f32; 4],
) -> Option<Mesh> {
    let mut mesh = BuiltMesh::default();
    for ring in rings {
        if ring.len() < 2 {
            continue;
        }
        for index in 0..ring.len() {
            let a = ring[index];
            let b = ring[(index + 1) % ring.len()];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len = (dx * dx + dy * dy).sqrt();
            if len < 0.05 {
                continue;
            }
            let outward = outward_normal(ring, dx / len, dy / len);
            let ao = [a[0] + outward[0] * thickness, a[1] + outward[1] * thickness];
            let bo = [b[0] + outward[0] * thickness, b[1] + outward[1] * thickness];
            mesh.push_quad(
                [
                    [ao[0], ao[1], z0],
                    [bo[0], bo[1], z0],
                    [bo[0], bo[1], z1],
                    [ao[0], ao[1], z1],
                ],
                [outward[0], outward[1], 0.0],
                color,
            );
            mesh.push_quad(
                [
                    [b[0], b[1], z0],
                    [a[0], a[1], z0],
                    [a[0], a[1], z1],
                    [b[0], b[1], z1],
                ],
                [-outward[0], -outward[1], 0.0],
                color,
            );
            mesh.push_quad(
                [
                    [a[0], a[1], z1],
                    [b[0], b[1], z1],
                    [bo[0], bo[1], z1],
                    [ao[0], ao[1], z1],
                ],
                [0.0, 0.0, 1.0],
                color,
            );
        }
    }
    mesh.into_mesh()
}

fn outward_normal(ring: &[[f32; 2]], dx: f32, dy: f32) -> [f32; 2] {
    if signed_area(ring) < 0.0 {
        [-dy, dx]
    } else {
        [dy, -dx]
    }
}

fn signed_area(ring: &[[f32; 2]]) -> f32 {
    let mut sum = 0.0;
    for index in 0..ring.len() {
        let next = (index + 1) % ring.len();
        sum += ring[index][0] * ring[next][1] - ring[next][0] * ring[index][1];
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
    fn push_quad(&mut self, mut quad: [[f32; 3]; 4], want: [f32; 3], color: [f32; 4]) {
        let normal = face_normal(quad[0], quad[1], quad[2]);
        let facing = normal[0] * want[0] + normal[1] * want[1] + normal[2] * want[2];
        let normal = if facing >= 0.0 {
            normal
        } else {
            quad = [quad[0], quad[3], quad[2], quad[1]];
            [-normal[0], -normal[1], -normal[2]]
        };
        let base = self.positions.len() as u32;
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
            Some(mesh_from(
                self.positions,
                self.normals,
                self.uvs,
                self.colors,
                self.indices,
            ))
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

fn mesh_from(
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
) -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::image::{ImageFilterMode, ImageSampler};
    use sim::deck_hull;

    #[test]
    fn deck_texture_is_fine_and_linear() {
        let image = procedural_deck_plan_texture_image();
        assert_eq!(image.width(), 512);
        assert_eq!(image.height(), 512);
        let ImageSampler::Descriptor(descriptor) = &image.sampler else {
            panic!("deck paint should set its own sampler");
        };
        assert_eq!(descriptor.mag_filter, ImageFilterMode::Linear);
        assert_eq!(descriptor.min_filter, ImageFilterMode::Linear);
        let bytes = image.data.as_deref().expect("deck paint bytes");
        let row = 1u32;
        let brightness = |x: u32| {
            let i = ((row * image.width() + x) * 4) as usize;
            u32::from(bytes[i]) + u32::from(bytes[i + 1]) + u32::from(bytes[i + 2])
        };
        let changes = (1..image.width())
            .filter(|x| brightness(*x) != brightness(x - 1))
            .count();
        assert!(
            changes > 8,
            "one row should change brightness more than 8 times, got {changes}"
        );
        let pair_m = DECK_TEXEL_M * 8.0;
        assert!(
            pair_m < 0.4,
            "plank pair {pair_m} m should stay under 0.4 m"
        );
    }

    #[test]
    fn deck_pattern_weight_skips_walls() {
        assert_eq!(deck_pattern_weight(0.2), 0.0);
        assert_eq!(deck_pattern_weight(0.95), 1.0);
    }

    fn ring(poly: &[bevy::math::Vec2]) -> Vec<[f32; 2]> {
        poly.iter().map(|point| [point.x, point.y]).collect()
    }

    #[test]
    fn hull_plate_reaches_the_bow_and_accepts_the_park_hole() {
        let lower = deck_hull(0);
        let outline = ring(&lower.outlines[0]);
        let plate = ship_hull_plate(&outline, &[]).expect("waterline plate");
        let positions = plate
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|values| match values {
                bevy::mesh::VertexAttributeValues::Float32x3(values) => Some(values),
                _ => None,
            })
            .expect("positions");
        assert!(positions.iter().any(|point| point[0] > 360.0));
        assert!(positions.iter().any(|point| point[0] < 1.0));

        let park = deck_hull(9);
        let outline = ring(&park.outlines[0]);
        let holes: Vec<Vec<[f32; 2]>> = park.holes.iter().map(|hole| ring(hole)).collect();
        assert!(ship_hull_plate(&outline, &holes).is_some());
        let rail = ship_bulwark_mesh(&holes, 0.0, 1.1, 0.28, [0.7, 0.8, 0.78, 1.0]);
        assert!(rail.is_some());
    }

    #[test]
    fn draft_marks_show_keel_tank_top_and_waterline() {
        let mesh = super::draft_marks_mesh().expect("marks");
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(points)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        let keel = -INNER_BOTTOM_M;
        let water = DRAFT_M - INNER_BOTTOM_M;
        assert!(points.iter().any(|point| (point[2] - keel).abs() < 0.2));
        assert!(points
            .iter()
            .any(|point| point[2] < 0.0 && point[2] > keel + 0.4));
        assert!(points.iter().any(|point| (point[2] - water).abs() < 0.2));
        assert!(points.iter().any(|point| point[1] < 0.0));
        assert!(points.iter().any(|point| point[1] > SHIP_BEAM_M));
    }

    #[test]
    fn zone_lines_stay_on_the_deck() {
        let mesh = zone_cut_mesh(9).expect("cabin lines");
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(points)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        assert!(points.iter().any(|point| point[1] > 50.0));
        assert!(
            !points
                .iter()
                .any(|point| (point[0] - 170.827).abs() < 0.3 && (point[1] - 32.5).abs() < 2.0),
            "a zone line crosses the park opening"
        );
        let water = zone_cut_mesh(0).expect("waterline lines");
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(points)) =
            water.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        assert!(points.iter().all(|point| point[1] > 8.0 && point[1] < 58.0));
    }
}
