//! First-person-scale island in the 3D sea: land, farms, factories, warehouses, and people.

use bevy::prelude::*;
use sim::{island_center, IslandView, ISLAND_SIDE_M};

const LAND_HEIGHT_M: f32 = 28.0;
/// Land cuboid is sunk 4 m, so the walking surface sits at 24 m.
const LAND_TOP_M: f32 = LAND_HEIGHT_M - 4.0;
const PEOPLE_MARKERS: usize = 200;

#[derive(Component)]
pub struct IslandScenery;

pub fn spawn_island(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    island: &IslandView,
) {
    let origin = Vec3::new(island.origin_x_m as f32, island.origin_y_m as f32, 0.0);
    let side = island.side_m as f32;
    let land = materials.add(StandardMaterial {
        base_color: Color::srgb(0.42, 0.52, 0.28),
        perceptual_roughness: 0.95,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(side, side, LAND_HEIGHT_M))),
        MeshMaterial3d(land),
        Transform::from_translation(
            origin + Vec3::new(side * 0.5, side * 0.5, LAND_HEIGHT_M * 0.5 - 4.0),
        ),
        IslandScenery,
        Name::new("Island"),
    ));

    spawn_block(
        commands,
        meshes,
        materials,
        "Island farms",
        origin + Vec3::new(side * 0.28, side * 0.62, LAND_TOP_M + 3.0),
        Vec3::new(3_200.0, 2_400.0, 6.0),
        Color::srgb(0.55, 0.62, 0.22),
    );
    spawn_block(
        commands,
        meshes,
        materials,
        "Island factories",
        origin + Vec3::new(side * 0.70, side * 0.38, LAND_TOP_M + 18.0),
        Vec3::new(900.0, 700.0, 36.0),
        Color::srgb(0.45, 0.46, 0.48),
    );
    spawn_block(
        commands,
        meshes,
        materials,
        "Island warehouses",
        origin + Vec3::new(side * 0.62, side * 0.22, LAND_TOP_M + 12.0),
        Vec3::new(700.0, 500.0, 24.0),
        Color::srgb(0.62, 0.50, 0.28),
    );
    spawn_block(
        commands,
        meshes,
        materials,
        "Island quarry",
        origin + Vec3::new(side * 0.18, side * 0.22, LAND_TOP_M + 5.0),
        Vec3::new(800.0, 600.0, 10.0),
        Color::srgb(0.55, 0.54, 0.50),
    );
    spawn_block(
        commands,
        meshes,
        materials,
        "Island town",
        origin + Vec3::new(side * 0.48, side * 0.42, LAND_TOP_M + 8.0),
        Vec3::new(1_400.0, 1_100.0, 16.0),
        Color::srgb(0.72, 0.62, 0.48),
    );

    let tree = materials.add(StandardMaterial {
        base_color: Color::srgb(0.18, 0.38, 0.16),
        perceptual_roughness: 0.9,
        ..default()
    });
    for index in 0..40 {
        let x = origin.x + 600.0 + (index % 8) as f32 * 180.0;
        let y = origin.y + side - 1_400.0 - (index / 8) as f32 * 160.0;
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(18.0, 18.0, 42.0))),
            MeshMaterial3d(tree.clone()),
            Transform::from_translation(Vec3::new(x, y, LAND_TOP_M + 21.0)),
            IslandScenery,
        ));
    }

    let person = materials.add(StandardMaterial {
        base_color: Color::srgb(0.82, 0.68, 0.52),
        perceptual_roughness: 0.7,
        ..default()
    });
    let living = island.living.max(1) as usize;
    let markers = PEOPLE_MARKERS.min(living);
    for index in 0..markers {
        let col = (index % 20) as f32;
        let row = (index / 20) as f32;
        let x = origin.x + side * 0.42 + col * 28.0;
        let y = origin.y + side * 0.36 + row * 28.0;
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(8.0, 8.0, 18.0))),
            MeshMaterial3d(person.clone()),
            Transform::from_translation(Vec3::new(x, y, LAND_TOP_M + 9.0)),
            IslandScenery,
            Name::new("Islander"),
        ));
    }
}

fn spawn_block(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    name: &str,
    center: Vec3,
    size: Vec3,
    color: Color,
) {
    let material = materials.add(StandardMaterial {
        base_color: color,
        perceptual_roughness: 0.85,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(size.x, size.y, size.z))),
        MeshMaterial3d(material),
        Transform::from_translation(center),
        IslandScenery,
        Name::new(name.to_string()),
    ));
}

pub fn island_goto_targets() -> [(&'static str, Vec3); 6] {
    let [cx, cy] = island_center();
    let origin_x = cx as f32 - ISLAND_SIDE_M as f32 * 0.5;
    let origin_y = cy as f32 - ISLAND_SIDE_M as f32 * 0.5;
    let side = ISLAND_SIDE_M as f32;
    [
        ("Island", Vec3::new(cx as f32, cy as f32, 40.0)),
        (
            "Island farms",
            Vec3::new(origin_x + side * 0.28, origin_y + side * 0.62, 40.0),
        ),
        (
            "Island factories",
            Vec3::new(origin_x + side * 0.70, origin_y + side * 0.38, 50.0),
        ),
        (
            "Island warehouses",
            Vec3::new(origin_x + side * 0.62, origin_y + side * 0.22, 46.0),
        ),
        (
            "Island quarry",
            Vec3::new(origin_x + side * 0.18, origin_y + side * 0.22, 36.0),
        ),
        (
            "Island town",
            Vec3::new(origin_x + side * 0.48, origin_y + side * 0.42, 44.0),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::{island_distance_m, Island};

    #[test]
    fn island_view_sits_on_the_simulated_square() {
        let island = Island::open();
        let view = island.view();
        assert!((view.side_m - 10_000.0).abs() < 1e-9);
        assert!((island_distance_m() - 25_000.0).abs() < 1e-6);
        let targets = island_goto_targets();
        assert_eq!(targets[0].0, "Island");
        assert!((targets[0].1.y - island_center()[1] as f32).abs() < 1.0);
    }
}
