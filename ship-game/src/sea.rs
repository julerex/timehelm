//! Sea surface and the skirt that closes the gap under deck 0.
//!
//! The sea has its own material. Sharing the clip material would paint the deck planks on the water.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology, VertexAttributeValues};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use sim::{SHIP_BEAM_M, SHIP_LENGTH_M};

use crate::venue_props::POOL;

const SEA_SHADER: &str = concat!("embedded://", env!("CARGO_CRATE_NAME"), "/shaders/sea.wgsl");
pub const SEA_SIDE: usize = 64;
pub const SEA_REST_Z: f32 = -0.4;
const SKIRT_Z1: f32 = 0.05;
/// Same paint as `ship_hull_plate`. The skirt does not call that builder.
const HULL_PLATE_COLOR: [f32; 4] = [0.56, 0.63, 0.70, 1.0];

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct SeaMaterial {
    /// `.xyz` toward the sun. `.w` diffuse gain, matching the clip sun uniform.
    #[uniform(0)]
    pub sun: Vec4,
    /// `.xyz` camera position. `.w` specular gain.
    #[uniform(0)]
    pub eye: Vec4,
    /// `.x` seconds. The pool triangles read the same uniform.
    #[uniform(0)]
    pub time: Vec4,
    /// Horizon fog from [`crate::sky::sky_fog`].
    #[uniform(0)]
    pub fog: Vec4,
}

impl Material for SeaMaterial {
    fn fragment_shader() -> ShaderRef {
        SEA_SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Opaque
    }

    /// Lift can put the eye under the water. Keep the surface visible from below.
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

pub struct SeaPlugin;

impl Plugin for SeaPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<SeaMaterial>::default());
    }
}

#[derive(Resource, Clone)]
pub struct SharedSeaMaterial(pub Handle<SeaMaterial>);

#[derive(Component)]
pub struct SeaSurface;

pub fn displace_sea(x: f32, y: f32, time: f32) -> f32 {
    0.08 * (0.06 * x + 1.3 * time).sin() + 0.05 * (0.11 * y - 0.9 * time).sin()
}

pub struct SeaGrid {
    pub positions: Vec<[f32; 3]>,
}

/// 64 by 64 vertices covering four lengths and four beams, rest height [`SEA_REST_Z`].
pub fn sea_rest_grid() -> SeaGrid {
    let n = SEA_SIDE;
    let extent_x = 4.0 * SHIP_LENGTH_M;
    let extent_y = 4.0 * SHIP_BEAM_M;
    let x0 = SHIP_LENGTH_M * 0.5 - extent_x * 0.5;
    let y0 = SHIP_BEAM_M * 0.5 - extent_y * 0.5;
    let mut positions = Vec::with_capacity(n * n);
    for iy in 0..n {
        let y = y0 + (iy as f32 / (n - 1) as f32) * extent_y;
        for ix in 0..n {
            let x = x0 + (ix as f32 / (n - 1) as f32) * extent_x;
            positions.push([x, y, SEA_REST_Z]);
        }
    }
    SeaGrid { positions }
}

/// Flat water from the near grid out past the island, 25 km to port.
pub fn far_sea_mesh() -> Mesh {
    let half = 45_000.0;
    let cx = SHIP_LENGTH_M * 0.5;
    let cy = SHIP_BEAM_M * 0.5;
    // Wave troughs reach SEA_REST_Z - 0.13. Keep the far sheet below that.
    let z = SEA_REST_Z - 0.20;
    colored_mesh(
        vec![
            [cx - half, cy - half, z],
            [cx + half, cy - half, z],
            [cx + half, cy + half, z],
            [cx - half, cy + half, z],
        ],
        vec![[0.0, 0.0, 1.0]; 4],
        vec![[0.0, 0.0]; 4],
        vec![[1.0, 1.0, 1.0, 1.0]; 4],
        vec![0, 1, 2, 0, 2, 3],
    )
}

pub fn sea_mesh(time: f32) -> Mesh {
    let grid = sea_rest_grid();
    let mut positions = grid.positions;
    let mut normals = Vec::with_capacity(positions.len());
    for point in &mut positions {
        point[2] = SEA_REST_Z + displace_sea(point[0], point[1], time);
        normals.push(sea_normal(point[0], point[1], time));
    }
    let n = SEA_SIDE;
    let mut indices = Vec::with_capacity((n - 1) * (n - 1) * 6);
    for iy in 0..n - 1 {
        for ix in 0..n - 1 {
            let i = (iy * n + ix) as u32;
            let row = n as u32;
            indices.extend_from_slice(&[i, i + 1, i + row, i + 1, i + row + 1, i + row]);
        }
    }
    let white = vec![[1.0, 1.0, 1.0, 1.0]; positions.len()];
    let uvs = vec![[0.0, 0.0]; positions.len()];
    colored_mesh(positions, normals, uvs, white, indices)
}

/// Vertical band on the deck 0 outline, from the sea rest height up to just over the waterline.
pub fn sea_skirt_mesh(outline: &[[f32; 2]]) -> Option<Mesh> {
    if outline.len() < 3 {
        return None;
    }
    let mut mesh = BuiltMesh::default();
    let area = signed_area(outline);
    for index in 0..outline.len() {
        let a = outline[index];
        let b = outline[(index + 1) % outline.len()];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.05 {
            continue;
        }
        let outward = if area < 0.0 {
            [-dy / len, dx / len]
        } else {
            [dy / len, -dx / len]
        };
        mesh.push_quad(
            [
                [a[0], a[1], SEA_REST_Z],
                [b[0], b[1], SEA_REST_Z],
                [b[0], b[1], SKIRT_Z1],
                [a[0], a[1], SKIRT_Z1],
            ],
            [outward[0], outward[1], 0.0],
            HULL_PLATE_COLOR,
        );
    }
    mesh.into_mesh()
}

pub fn animate_sea(
    time: Res<Time>,
    shared: Option<Res<SharedSeaMaterial>>,
    mut materials: ResMut<Assets<SeaMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    surfaces: Query<&Mesh3d, With<SeaSurface>>,
    lights: Query<&Transform, With<DirectionalLight>>,
    cameras: Query<&Transform, With<Camera3d>>,
) {
    let Some(shared) = shared else {
        return;
    };
    let Some(material) = materials.get_mut(&shared.0) else {
        return;
    };
    let elapsed = time.elapsed_secs();
    material.time.x = elapsed;
    if let Ok(light) = lights.single() {
        let to_sun = light.back();
        material.sun.x = to_sun.x;
        material.sun.y = to_sun.y;
        material.sun.z = to_sun.z;
    }
    if let Ok(camera) = cameras.single() {
        material.eye.x = camera.translation.x;
        material.eye.y = camera.translation.y;
        material.eye.z = camera.translation.z;
    }
    for mesh_3d in &surfaces {
        let Some(mesh) = meshes.get_mut(&mesh_3d.0) else {
            continue;
        };
        displace_mesh(mesh, elapsed);
    }
}

fn sea_normal(x: f32, y: f32, time: f32) -> [f32; 3] {
    let dzdx = 0.08 * 0.06 * (0.06 * x + 1.3 * time).cos();
    let dzdy = 0.05 * 0.11 * (0.11 * y - 0.9 * time).cos();
    let nx = -dzdx;
    let ny = -dzdy;
    let len = (nx * nx + ny * ny + 1.0).sqrt();
    [nx / len, ny / len, 1.0 / len]
}

fn displace_mesh(mesh: &mut Mesh, time: f32) {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    else {
        return;
    };
    for point in positions.iter_mut() {
        point[2] = SEA_REST_Z + displace_sea(point[0], point[1], time);
    }
    let normals: Vec<[f32; 3]> = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(positions)) => positions
            .iter()
            .map(|point| sea_normal(point[0], point[1], time))
            .collect(),
        _ => return,
    };
    if let Some(VertexAttributeValues::Float32x3(values)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    {
        for (value, normal) in values.iter_mut().zip(normals) {
            *value = normal;
        }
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
            Some(colored_mesh(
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

/// Pool triangles leave the clip mesh so they can wear [`SeaMaterial`].
/// The clip mesh keeps every other triangle, including wastewater tank tops.
pub fn split_pool_mesh(mesh: &Mesh) -> (Option<Mesh>, Option<Mesh>) {
    let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(values)) => values.clone(),
        _ => return (Some(mesh.clone()), None),
    };
    let colors = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
        Some(VertexAttributeValues::Float32x4(values)) => values.clone(),
        _ => return (Some(mesh.clone()), None),
    };
    let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(values)) => values.clone(),
        _ => vec![[0.0, 0.0, 1.0]; positions.len()],
    };
    let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(values)) => values.clone(),
        _ => vec![[0.0, 0.0]; positions.len()],
    };
    let indices = match mesh.indices() {
        Some(Indices::U32(values)) => values.clone(),
        Some(Indices::U16(values)) => values.iter().copied().map(u32::from).collect(),
        None => (0..positions.len() as u32).collect(),
    };
    let mut clip = SplitAccum::new(positions.len());
    let mut pool = SplitAccum::new(positions.len());
    for triangle in indices.as_chunks::<3>().0 {
        let corners = [
            triangle[0] as usize,
            triangle[1] as usize,
            triangle[2] as usize,
        ];
        let target = if corners.iter().all(|index| is_pool_color(&colors[*index])) {
            &mut pool
        } else {
            &mut clip
        };
        for index in corners {
            target.push(index, &positions, &normals, &uvs, &colors);
        }
    }
    (clip.into_mesh(), pool.into_mesh())
}

fn is_pool_color(color: &[f32; 4]) -> bool {
    color
        .iter()
        .zip(POOL)
        .all(|(got, want)| (got - want).abs() < 1e-4)
}

struct SplitAccum {
    remap: Vec<Option<u32>>,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl SplitAccum {
    fn new(vertex_count: usize) -> Self {
        Self {
            remap: vec![None; vertex_count],
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            colors: Vec::new(),
            indices: Vec::new(),
        }
    }

    fn push(
        &mut self,
        index: usize,
        positions: &[[f32; 3]],
        normals: &[[f32; 3]],
        uvs: &[[f32; 2]],
        colors: &[[f32; 4]],
    ) {
        let mapped = if let Some(mapped) = self.remap[index] {
            mapped
        } else {
            let mapped = self.positions.len() as u32;
            self.remap[index] = Some(mapped);
            self.positions.push(positions[index]);
            self.normals
                .push(normals.get(index).copied().unwrap_or([0.0, 0.0, 1.0]));
            self.uvs.push(uvs.get(index).copied().unwrap_or([0.0, 0.0]));
            self.colors.push(colors[index]);
            mapped
        };
        self.indices.push(mapped);
    }

    fn into_mesh(self) -> Option<Mesh> {
        if self.indices.is_empty() {
            None
        } else {
            Some(colored_mesh(
                self.positions,
                self.normals,
                self.uvs,
                self.colors,
                self.indices,
            ))
        }
    }
}

fn colored_mesh(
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

    #[test]
    fn sea_crests_stay_below_deck_floor() {
        for iy in 0..20 {
            for ix in 0..20 {
                let x = ix as f32 * 18.0;
                let y = iy as f32 * 3.0;
                for step in 0..4 {
                    let height = displace_sea(x, y, step as f32 * 1.4);
                    assert!(
                        height < 0.15,
                        "crest {height} at ({x}, {y}) would meet the deck 0 plate"
                    );
                }
            }
        }
    }

    #[test]
    fn sea_grid_is_64_and_wider_than_the_hull() {
        let grid = sea_rest_grid();
        assert_eq!(grid.positions.len(), 64 * 64);
        let min_x = grid
            .positions
            .iter()
            .map(|point| point[0])
            .fold(f32::MAX, f32::min);
        let max_x = grid
            .positions
            .iter()
            .map(|point| point[0])
            .fold(f32::MIN, f32::max);
        assert!(max_x - min_x >= 2.0 * SHIP_LENGTH_M);
        assert!(grid.positions.iter().all(|point| point[2] == SEA_REST_Z));
    }

    #[test]
    fn far_sea_sits_below_wave_troughs() {
        let mesh = far_sea_mesh();
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .expect("positions")
            .as_float3()
            .expect("float3");
        let trough = SEA_REST_Z - 0.13;
        assert!(positions.iter().all(|point| point[2] < trough));
    }

    #[test]
    fn split_pool_mesh_keeps_tank_water() {
        use crate::venue_props::WATER;

        let positions = vec![
            [0.0, 0.0, 0.2],
            [2.0, 0.0, 0.2],
            [2.0, 2.0, 0.2],
            [0.0, 2.0, 0.2],
            [4.0, 0.0, 1.4],
            [6.0, 0.0, 1.4],
            [6.0, 2.0, 1.4],
            [4.0, 2.0, 1.4],
        ];
        let mesh = colored_mesh(
            positions.clone(),
            vec![[0.0, 0.0, 1.0]; 8],
            vec![[0.0, 0.0]; 8],
            vec![POOL, POOL, POOL, POOL, WATER, WATER, WATER, WATER],
            vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
        );
        let (clip, sea) = split_pool_mesh(&mesh);
        let sea = sea.expect("pool water");
        let clip = clip.expect("tank water");
        assert!(colors_of(&sea).iter().all(|color| same_color(color, &POOL)));
        assert!(colors_of(&clip)
            .iter()
            .all(|color| same_color(color, &WATER)));
        let mut got = positions_of(&sea);
        got.extend(positions_of(&clip));
        let mut want = positions;
        sort_points(&mut got);
        sort_points(&mut want);
        assert_eq!(got, want);
    }

    fn colors_of(mesh: &Mesh) -> Vec<[f32; 4]> {
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(values)) => values.clone(),
            _ => Vec::new(),
        }
    }

    fn positions_of(mesh: &Mesh) -> Vec<[f32; 3]> {
        match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(values)) => values.clone(),
            _ => Vec::new(),
        }
    }

    fn same_color(got: &[f32; 4], want: &[f32; 4]) -> bool {
        got.iter()
            .zip(want)
            .all(|(left, right)| (left - right).abs() < 1e-5)
    }

    fn sort_points(points: &mut [[f32; 3]]) {
        points.sort_by(|left, right| {
            left[0]
                .total_cmp(&right[0])
                .then(left[1].total_cmp(&right[1]))
                .then(left[2].total_cmp(&right[2]))
        });
    }
}
