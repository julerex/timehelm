//! Read-only 3D view of the persistent ship.
//!
//! The deck you have open shows its rooms. Decks below it keep the outer shell
//! and a lid, so you see the outside of the ship there instead of those rooms.
//!
//! Camera actions live in a leafwing action map. Press K for the keymap, H for help,
//! and G for the goto palette.
//! Interaction actions are registered and left unbound.

use crate::balcony_glass::{
    balcony_glass_mesh, glass_cut_z, glass_material, linear_sky, sync_glass, GlassMaterial,
    GlassPlugin, SharedGlassMaterial,
};
use crate::cabin_marks::{
    bulkhead_mesh, corridor_runner_mesh, deck_fitting_mesh, door_frame_mesh, door_leaf_mesh,
    door_placements, opening_width, PARTITION_HEIGHT_M,
};
use crate::deck_geometry::{
    deck_plan_size, draft_marks_mesh, extruded_polygon_deck_mesh,
    procedural_deck_plan_texture_image, ship_bulwark_mesh, ship_hull_plate, zone_cut_mesh,
    HULL_PLATE_HALF_THICKNESS_M,
};
use crate::goto::{locations_for_world, typed_char, GotoLocation, GotoPalette};
use crate::island_view::spawn_island;
use crate::lamps::{lamp_uniform, LAMP_LIMIT};
use crate::sea::{
    animate_sea, far_sea_mesh, sea_mesh, sea_skirt_mesh, split_pool_mesh, SeaMaterial, SeaPlugin,
    SeaSurface, SharedSeaMaterial,
};
use crate::shader_embed::ShipShaderEmbedPlugin;
use crate::shared::{asset_plugin, primary_window};
use crate::sky::{sky_cubemap_image_lit, sky_fog_lit, skybox_brightness};
use crate::sun_shadow::shadow_field;
use crate::venue_props::{lifeboat_mesh, venue_mesh, LIFEBOAT_DECK};
use crate::viewer_net::{drain_inbox, start_inbox, LiveWorld};
use bevy::camera::ScalingMode;
use bevy::core_pipeline::Skybox;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::{MouseMotion, MouseScrollUnit, MouseWheel};
use bevy::input::ButtonState;
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::pbr::{Material, MaterialPlugin, MeshMaterial3d};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use leafwing_input_manager::prelude::*;
use sim::{
    contents_label, deck_hull, florida_daylight, florida_sun_azimuth_deg,
    florida_sun_elevation_deg, format_unix_florida, point_in_polygon, segment_crosses_span,
    CrewView, EdgeSpan, RoomKind, RoomView, WorldSnapshot, DECK_COUNT, DECK_HEIGHT_M, DECK_NAMES,
    SHIP_BEAM_M, SHIP_LENGTH_M,
};
use std::collections::{HashMap, HashSet};

/// Keyboard pan (metres per second). Slowed from 520 so a hold stays steerable across the hull.
const CAMERA_PAN_SPEED_M_S: f32 = 100.0;
const CAMERA_VERTICAL_SPEED_M_S: f32 = 260.0;
const CAMERA_YAW_SPEED_RAD_S: f32 = 1.75;
/// Slow enough that a one-second hold stays inside [`CAM_PITCH_MIN`]..[`CAM_PITCH_MAX`].
const CAMERA_PITCH_SPEED_RAD_S: f32 = 0.5;
const CAMERA_DOLLY_SPEED_M_S: f32 = 520.0;
/// How long one press of T keeps the target beacon lit.
const TARGET_BEACON_SECONDS: f32 = 2.0;
/// Sphere drawn at `rig.target` so the beacon stays visible in the 3D view.
const TARGET_BEACON_MESH_RADIUS_M: f32 = 1.5;
/// Red wash on the clip shader. `.w` of the beacon uniform. Zero means off.
const TARGET_BEACON_RADIUS_M: f32 = 22.0;
const CAMERA_SCROLL_ZOOM_FACTOR: f32 = 0.12;
const CAMERA_MOUSE_ORBIT_SENS: f32 = 0.005;
const CAMERA_MOUSE_PAN_SENS: f32 = 0.0022;
const CAM_DEFAULT_DISTANCE_M: f32 = 44.0;
const CAM_MIN_DISTANCE_M: f32 = 5.0;
const CAM_MAX_DISTANCE_M: f32 = 28_000.0;
/// Dolly that frames the 10 km island after a goto jump.
const CAM_ISLAND_DISTANCE_M: f32 = 6_500.0;
const CAM_ISLAND_PITCH: f32 = 0.55;
/// Perspective far plane. Covers a full dolly plus the island, 25 km from the ship.
const PERSPECTIVE_FAR_M: f32 = 80_000.0;
/// Fast pan once the camera has pulled back toward the island.
const CAMERA_FAR_PAN_SPEED_M_S: f32 = 2_000.0;
const CAM_PITCH_MIN: f32 = 0.15;
const CAM_PITCH_MAX: f32 = 1.42;
const FLOOR_THICKNESS_M: f32 = 0.22;
/// Top of the white outer band, metres above the deck floor.
const SHELL_TOP_M: f32 = 2.45;
/// Keeps the lid just under the wall's top face.
const LID_CLEARANCE_M: f32 = 0.02;
const CREW_SCALE: f32 = 0.55;
const CREW_MODELS: [&str; 18] = [
    "character-a.glb",
    "character-b.glb",
    "character-c.glb",
    "character-d.glb",
    "character-e.glb",
    "character-f.glb",
    "character-g.glb",
    "character-h.glb",
    "character-i.glb",
    "character-j.glb",
    "character-k.glb",
    "character-l.glb",
    "character-m.glb",
    "character-n.glb",
    "character-o.glb",
    "character-p.glb",
    "character-q.glb",
    "character-r.glb",
];

const CLIP_SHADER_FORWARD: &str = concat!(
    "embedded://",
    env!("CARGO_CRATE_NAME"),
    "/shaders/ship_clip_forward.wgsl"
);
const CLIP_SHADER_PREPASS: &str = concat!(
    "embedded://",
    env!("CARGO_CRATE_NAME"),
    "/shaders/ship_clip_prepass.wgsl"
);
/// Diffuse gain in [`ShipClipMaterial::sun`]. Tuned so a sunlit deck stays near the old flat albedo.
const SUN_DIFFUSE_GAIN: f32 = 1.15;
/// Specular gain in [`ShipClipMaterial::eye`], applied only on near-vertical faces.
const SUN_SPECULAR_GAIN: f32 = 0.16;

/// Controls a viewer can perform. [`ViewerAction::Interact`] stays unbound.
#[derive(Actionlike, PartialEq, Eq, Clone, Copy, Debug, Hash, Reflect)]
enum ViewerAction {
    #[actionlike(DualAxis)]
    Pan,
    #[actionlike(Axis)]
    OrbitYaw,
    #[actionlike(Axis)]
    Pitch,
    #[actionlike(Axis)]
    Lift,
    #[actionlike(Axis)]
    Dolly,
    #[actionlike(Button)]
    DeckUp,
    #[actionlike(Button)]
    DeckDown,
    #[actionlike(Button)]
    Keymap,
    #[actionlike(Button)]
    Help,
    #[actionlike(Button)]
    Goto,
    #[actionlike(Button)]
    Plan,
    #[actionlike(Button)]
    Beacon,
    #[actionlike(Button)]
    OrbitDrag,
    #[actionlike(Button)]
    PanDrag,
    #[actionlike(Button)]
    Interact,
}

struct Binding {
    action: &'static str,
    keys: &'static str,
    available: bool,
}

const BINDINGS: &[Binding] = &[
    Binding {
        action: "Pan",
        keys: "W A S D",
        available: true,
    },
    Binding {
        action: "Orbit",
        keys: "Q / E, or right-drag",
        available: true,
    },
    Binding {
        action: "Pitch",
        keys: "R / F",
        available: true,
    },
    Binding {
        action: "Lift",
        keys: "C / V",
        available: true,
    },
    Binding {
        action: "Beacon",
        keys: "T",
        available: true,
    },
    Binding {
        action: "Dolly",
        keys: "Z / X, or scroll wheel",
        available: true,
    },
    Binding {
        action: "Pan (mouse)",
        keys: "Middle-drag",
        available: true,
    },
    Binding {
        action: "Deck",
        keys: "Page Up / Page Down",
        available: true,
    },
    Binding {
        action: "Keymap",
        keys: "K",
        available: true,
    },
    Binding {
        action: "Help",
        keys: "H",
        available: true,
    },
    Binding {
        action: "Goto",
        keys: "G",
        available: true,
    },
    Binding {
        action: "Plan",
        keys: "P",
        available: true,
    },
    Binding {
        action: "Interact",
        keys: "Not available to viewers",
        available: false,
    },
];

#[derive(Component)]
struct GameCamera3d;

#[derive(Component)]
struct StatusText;

#[derive(Component)]
struct HoverText;

#[derive(Component)]
struct KeymapPanel;

#[derive(Component)]
struct GotoPanel;

#[derive(Component)]
struct GotoQueryText;

#[derive(Component)]
struct GotoSuggestionsText;

#[derive(Component)]
struct CrewBody {
    id: u32,
    from: Vec3,
    to: Vec3,
    started: f32,
    deck: u8,
}

#[derive(Resource, Clone, Copy)]
struct FloridaSky {
    unix: i64,
    daylight: f32,
}

impl FloridaSky {
    fn from_unix(unix: i64) -> Self {
        Self {
            unix,
            daylight: florida_daylight(unix),
        }
    }
}

#[derive(Resource, Clone)]
struct SkyImage(Handle<Image>);

#[derive(Component)]
struct DoorLeaf {
    deck: u8,
    yaw: f32,
    swing: f32,
    span: EdgeSpan,
    openness: f32,
}

#[derive(Resource)]
struct CameraRig {
    target: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
    island_framing: bool,
}

#[derive(Resource)]
struct CurrentDeck(usize);

/// Shell stays on every deck. Rooms show only on the open deck.
/// A lid closes each deck below the open one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DeckLayer {
    Shell,
    Interior,
    Lid,
}

#[derive(Component, Clone, Copy)]
struct DeckPart {
    deck: u8,
    layer: DeckLayer,
}

#[derive(Resource, Default)]
struct KeymapOpen(bool);

/// Red beacon left at the camera target by the T key.
#[derive(Resource, Default)]
struct ActiveBeacon {
    position: Vec3,
    remaining: f32,
}

#[derive(Component)]
struct TargetBeacon;

#[derive(Resource)]
struct BeaconBulb {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

#[derive(Resource)]
struct PlanView {
    enabled: bool,
    scale: f32,
}

#[derive(Resource, Default)]
struct ShipSpawned(bool);

#[derive(Resource, Clone)]
struct SharedClipMaterial(Handle<ShipClipMaterial>);

/// Eight cabin lamps written into [`ShipClipMaterial::lamps`] from [`sync_clip`].
#[derive(Resource, Clone, Copy)]
struct CabinLamps([Vec4; LAMP_LIMIT]);

/// Sun direction last written into the deck shadow grid.
#[derive(Resource)]
struct ShadowSun(Vec3);

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct ShipClipMaterial {
    /// `.x` = world Z of the deck cut (m). Fragments above it are discarded.
    #[uniform(0)]
    clip_data: Vec4,
    /// `.xyz` = world direction toward the sun. `.w` = [`SUN_DIFFUSE_GAIN`].
    #[uniform(0)]
    sun: Vec4,
    /// `.xyz` = camera position (m). `.w` = [`SUN_SPECULAR_GAIN`].
    #[uniform(0)]
    eye: Vec4,
    /// `.xyz` = lamp position (m). `.w` = radius (m). Zero radius marks an unused slot.
    #[uniform(0)]
    lamps: [Vec4; LAMP_LIMIT],
    /// `.xyz` = beacon position (m). `.w` = radius (m). Zero radius marks it off.
    #[uniform(0)]
    beacon: Vec4,
    /// `.xyz` = linear horizon from [`sky_fog`]. `.w` = fog density.
    #[uniform(0)]
    fog: Vec4,
    /// `.xy` = hull length and beam (m). `.zw` = deck-paint tile (m).
    #[uniform(0)]
    plan_size: Vec4,
    /// `.xy` = shadow grid origin (m). `.z` = span (m). `.w` = deck height (m).
    #[uniform(0)]
    shadow_domain: Vec4,
    #[texture(3, dimension = "2d_array")]
    #[sampler(4)]
    shadow_grid: Handle<Image>,
    #[texture(1)]
    #[sampler(2)]
    deck_pattern: Handle<Image>,
}

impl Material for ShipClipMaterial {
    fn fragment_shader() -> ShaderRef {
        CLIP_SHADER_FORWARD.into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        CLIP_SHADER_PREPASS.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        CLIP_ALPHA_MODE
    }
}

/// Opaque so walls, doors, floors, and machinery write depth and stay put while the camera orbits.
const CLIP_ALPHA_MODE: AlphaMode = AlphaMode::Opaque;

pub fn run_app_3d() {
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(primary_window()),
                    ..default()
                })
                .set(asset_plugin())
                .set(ImagePlugin::default_nearest()),
        )
        .add_plugins(ShipShaderEmbedPlugin)
        .add_plugins(MaterialPlugin::<ShipClipMaterial>::default())
        .add_plugins(SeaPlugin)
        .add_plugins(GlassPlugin)
        .add_plugins(InputManagerPlugin::<ViewerAction>::default())
        .insert_resource(start_inbox())
        .init_resource::<LiveWorld>()
        .insert_resource(CurrentDeck(8))
        .insert_resource(CameraRig::default_for_deck(8))
        .insert_resource(KeymapOpen(false))
        .insert_resource(GotoPalette::default())
        .insert_resource(ActiveBeacon::default())
        .insert_resource(PlanView {
            enabled: false,
            scale: 1.0,
        })
        .insert_resource(ShipSpawned(false))
        .insert_resource(FloridaSky::from_unix(wall_unix()))
        .insert_resource(ClearColor(Color::srgb(0.55, 0.72, 0.84)))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (
                drain_inbox,
                spawn_ship_once,
                sync_visible_crew,
                sync_crew,
                animate_crew,
                animate_doors,
                update_hud,
                hover_room,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                camera_controls,
                apply_camera,
                deck_and_keymap,
                goto_palette,
                sync_goto_panel,
                target_beacon,
                sync_clip,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (animate_sea, sync_glass)
                .after(spawn_ship_once)
                .after(apply_camera),
        )
        .add_systems(
            Update,
            sync_deck_layers
                .after(spawn_ship_once)
                .after(deck_and_keymap),
        )
        .add_systems(Update, sync_florida_cycle)
        .run();
}

impl CameraRig {
    fn default_for_deck(deck: usize) -> Self {
        // Starboard of Central Park, so the cabin row, the alley, and the trees share the frame.
        let dir = Vec3::new(-0.42, -0.58, 0.70).normalize();
        Self {
            target: Vec3::new(150.0, 18.0, (deck as f32 + 0.45) * DECK_HEIGHT_M),
            yaw: dir.y.atan2(dir.x),
            pitch: dir.z.asin(),
            distance: CAM_DEFAULT_DISTANCE_M,
            island_framing: false,
        }
    }

    fn restore_ship_view(&mut self, deck: usize) {
        let ship = Self::default_for_deck(deck);
        self.yaw = ship.yaw;
        self.pitch = ship.pitch;
        self.distance = ship.distance;
        self.island_framing = false;
    }
}

fn setup(
    mut commands: Commands,
    mut materials: ResMut<Assets<ShipClipMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut standard_materials: ResMut<Assets<StandardMaterial>>,
    deck: Res<CurrentDeck>,
) {
    let deck_pattern = images.add(procedural_deck_plan_texture_image());
    let sky_state = FloridaSky::from_unix(wall_unix());
    let sky = images.add(sky_cubemap_image_lit(sky_state.daylight));
    commands.insert_resource(SkyImage(sky.clone()));
    let sun_rotation = live_sun_rotation(wall_unix());
    let sun = sun_uniform(sun_rotation, sky_state.daylight);
    let shadows = shadow_field(sun.truncate());
    let shadow_grid = images.add(shadows.image);
    commands.insert_resource(ShadowSun(sun.truncate()));
    let clip_handle = materials.add(ShipClipMaterial {
        clip_data: Vec4::new(cut_z(deck.0), 0.0, 0.0, 0.0),
        sun,
        eye: eye_uniform(Vec3::ZERO),
        lamps: [Vec4::ZERO; LAMP_LIMIT],
        beacon: Vec4::ZERO,
        fog: sky_fog_lit(sky_state.daylight),
        plan_size: deck_plan_size(SHIP_LENGTH_M, SHIP_BEAM_M),
        shadow_domain: shadows.domain,
        shadow_grid,
        deck_pattern,
    });
    commands.insert_resource(SharedClipMaterial(clip_handle));
    commands.insert_resource(BeaconBulb {
        mesh: meshes.add(Sphere::new(TARGET_BEACON_MESH_RADIUS_M)),
        material: standard_materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.02, 0.01),
            emissive: LinearRgba::new(8.0, 0.2, 0.05, 1.0),
            unlit: true,
            ..default()
        }),
    });

    commands.spawn((
        Camera3d::default(),
        Camera {
            order: 0,
            ..default()
        },
        Transform::default(),
        perspective_projection(),
        Skybox {
            image: sky,
            brightness: skybox_brightness(),
            rotation: Quat::IDENTITY,
        },
        GameCamera3d,
    ));
    let ui_camera = commands
        .spawn((
            Camera2d,
            Camera {
                order: 1,
                clear_color: ClearColorConfig::None,
                ..default()
            },
        ))
        .id();

    commands.insert_resource(GlobalAmbientLight {
        color: Color::WHITE,
        brightness: 80.0 + 200.0 * sky_state.daylight,
        affects_lightmapped_meshes: true,
    });
    commands.spawn((
        DirectionalLight {
            illuminance: 400.0 + 13600.0 * sky_state.daylight,
            ..default()
        },
        Transform::from_rotation(sun_rotation),
    ));

    commands.spawn(viewer_input_map());
    spawn_hud(&mut commands, ui_camera);
}

fn pan_binding() -> VirtualDPad {
    // A strafes left. Q decreases yaw, which is what A used to do.
    VirtualDPad::new(KeyCode::KeyW, KeyCode::KeyS, KeyCode::KeyA, KeyCode::KeyD)
}

fn orbit_binding() -> VirtualAxis {
    VirtualAxis::new(KeyCode::KeyQ, KeyCode::KeyE)
}

fn viewer_input_map() -> InputMap<ViewerAction> {
    InputMap::default()
        .with_dual_axis(ViewerAction::Pan, pan_binding())
        .with_axis(ViewerAction::OrbitYaw, orbit_binding())
        .with_axis(
            ViewerAction::Pitch,
            VirtualAxis::new(KeyCode::KeyF, KeyCode::KeyR),
        )
        .with_axis(
            ViewerAction::Lift,
            VirtualAxis::new(KeyCode::KeyV, KeyCode::KeyC),
        )
        .with_axis(
            ViewerAction::Dolly,
            VirtualAxis::new(KeyCode::KeyZ, KeyCode::KeyX),
        )
        .with(ViewerAction::DeckUp, KeyCode::PageUp)
        .with(ViewerAction::DeckDown, KeyCode::PageDown)
        .with(ViewerAction::Keymap, KeyCode::KeyK)
        .with(ViewerAction::Help, KeyCode::KeyH)
        .with(ViewerAction::Goto, KeyCode::KeyG)
        .with(ViewerAction::Plan, KeyCode::KeyP)
        .with(ViewerAction::Beacon, KeyCode::KeyT)
        .with(ViewerAction::OrbitDrag, MouseButton::Right)
        .with(ViewerAction::PanDrag, MouseButton::Middle)
}

fn spawn_hud(commands: &mut Commands, ui_camera: Entity) {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                position_type: PositionType::Absolute,
                top: Val::Px(0.0),
                left: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                row_gap: Val::Px(2.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.12, 0.82)),
            UiTargetCamera(ui_camera),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("Time Helm — connecting"),
                TextFont {
                    font_size: 16.0,
                    ..default()
                },
                TextColor(Color::WHITE),
                StatusText,
            ));
            parent.spawn((
                Text::new("Hover a room"),
                TextFont {
                    font_size: 14.0,
                    ..default()
                },
                TextColor(Color::srgb(0.82, 0.88, 0.92)),
                HoverText,
            ));
        });

    let mut lines = String::from("Help\n");
    for binding in BINDINGS {
        let state = if binding.available { "" } else { " (locked)" };
        lines.push_str(&format!("{} - {}{state}\n", binding.action, binding.keys));
    }
    lines.push_str(
        "\nH opens this help page. G opens goto: type a room or deck, then Enter.\nViewers cannot change the ship. Interaction stays in the action map for later.",
    );

    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(88.0),
            left: Val::Px(12.0),
            padding: UiRect::all(Val::Px(12.0)),
            max_width: Val::Px(420.0),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::srgba(0.06, 0.09, 0.14, 0.92)),
        UiTargetCamera(ui_camera),
        KeymapPanel,
        children![(
            Text::new(lines),
            TextFont {
                font_size: 15.0,
                ..default()
            },
            TextColor(Color::srgb(0.92, 0.95, 0.98)),
        )],
    ));

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(102.0),
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(-210.0)),
                width: Val::Px(420.0),
                padding: UiRect::all(Val::Px(12.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.09, 0.14, 0.94)),
            UiTargetCamera(ui_camera),
            GotoPanel,
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("Goto"),
                TextFont {
                    font_size: 16.0,
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            parent.spawn((
                Text::new(""),
                TextFont {
                    font_size: 15.0,
                    ..default()
                },
                TextColor(Color::srgb(0.92, 0.95, 0.98)),
                GotoQueryText,
            ));
            parent.spawn((
                Text::new(""),
                TextFont {
                    font_size: 14.0,
                    ..default()
                },
                TextColor(Color::srgb(0.82, 0.88, 0.92)),
                GotoSuggestionsText,
            ));
        });
}

#[allow(
    clippy::too_many_arguments,
    reason = "the sea and balcony glass are spawned with the ship, beside the existing clip handle"
)]
fn spawn_ship_once(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut sea_materials: ResMut<Assets<SeaMaterial>>,
    mut glass_materials: ResMut<Assets<GlassMaterial>>,
    clip: Option<Res<SharedClipMaterial>>,
    live: Res<LiveWorld>,
    mut spawned: ResMut<ShipSpawned>,
    sky: Res<FloridaSky>,
    mut standard_materials: ResMut<Assets<StandardMaterial>>,
) {
    if spawned.0 || !live.is_changed() {
        return;
    }
    let Some(clip) = clip else {
        return;
    };
    let Some(snapshot) = live.snapshot.as_ref() else {
        return;
    };
    let sea = sea_materials.add(SeaMaterial {
        sun: sun_uniform(live_sun_rotation(sky.unix), sky.daylight),
        eye: Vec4::new(0.0, 0.0, 0.0, SUN_SPECULAR_GAIN),
        time: Vec4::ZERO,
        fog: sky_fog_lit(sky.daylight),
    });
    commands.insert_resource(SharedSeaMaterial(sea.clone()));
    for deck in 0..DECK_COUNT {
        let rooms: Vec<&RoomView> = snapshot
            .rooms
            .iter()
            .filter(|room| room.deck as usize == deck)
            .collect();
        if rooms.is_empty() {
            continue;
        }
        let deck_z = deck as f32 * DECK_HEIGHT_M;
        let floor_top = deck_z + FLOOR_THICKNESS_M;
        let interior = DeckPart {
            deck: deck as u8,
            layer: DeckLayer::Interior,
        };
        spawn_hull(&mut commands, &mut meshes, &clip.0, deck, deck_z);
        if deck == 0 {
            spawn_band(
                &mut commands,
                &mut meshes,
                &clip.0,
                draft_marks_mesh(),
                0.0,
                DeckPart {
                    deck: 0,
                    layer: DeckLayer::Shell,
                },
            );
        }
        if let Some(mesh) = deck_floor_mesh(&rooms) {
            spawn_layer(
                &mut commands,
                &mut meshes,
                &clip.0,
                mesh,
                Transform::from_xyz(0.0, 0.0, deck_z + FLOOR_THICKNESS_M * 0.5),
                interior,
            );
        }
        if let Some(mesh) = deck_wall_mesh(snapshot, deck as u8) {
            spawn_layer(
                &mut commands,
                &mut meshes,
                &clip.0,
                mesh,
                Transform::from_xyz(0.0, 0.0, floor_top),
                interior,
            );
        }
        for (mesh, z) in [
            bulkhead_mesh(&rooms).map(|mesh| (mesh, floor_top)),
            door_frame_mesh(&rooms).map(|mesh| (mesh, floor_top)),
            zone_cut_mesh(deck).map(|mesh| (mesh, floor_top)),
            corridor_runner_mesh(&rooms).map(|mesh| (mesh, floor_top)),
            deck_fitting_mesh(&rooms).map(|mesh| (mesh, floor_top)),
        ]
        .into_iter()
        .flatten()
        {
            spawn_layer(
                &mut commands,
                &mut meshes,
                &clip.0,
                mesh,
                Transform::from_xyz(0.0, 0.0, z),
                interior,
            );
        }
        if let Some(mesh) = venue_mesh(&rooms) {
            let (clip_part, pool_part) = split_pool_mesh(&mesh);
            if let Some(clip_part) = clip_part {
                spawn_layer(
                    &mut commands,
                    &mut meshes,
                    &clip.0,
                    clip_part,
                    Transform::from_xyz(0.0, 0.0, floor_top),
                    interior,
                );
            }
            if let Some(pool_part) = pool_part {
                commands.spawn((
                    Mesh3d(meshes.add(pool_part)),
                    MeshMaterial3d(sea.clone()),
                    Transform::from_xyz(0.0, 0.0, floor_top),
                    interior,
                ));
            }
        }
        if let Some(mesh) = (deck == LIFEBOAT_DECK).then(lifeboat_mesh).flatten() {
            spawn_layer(
                &mut commands,
                &mut meshes,
                &clip.0,
                mesh,
                Transform::from_xyz(0.0, 0.0, floor_top),
                DeckPart {
                    deck: deck as u8,
                    layer: DeckLayer::Shell,
                },
            );
        }
        let placements = door_placements(&rooms);
        if !placements.is_empty() {
            let leaf = meshes.add(door_leaf_mesh());
            for door in placements {
                commands.spawn((
                    Mesh3d(leaf.clone()),
                    MeshMaterial3d(clip.0.clone()),
                    Transform::from_xyz(door.hinge[0], door.hinge[1], floor_top)
                        .with_rotation(Quat::from_rotation_z(door.yaw))
                        .with_scale(Vec3::new(door.width, 1.0, 1.0)),
                    DoorLeaf {
                        deck: deck as u8,
                        yaw: door.yaw,
                        swing: door.swing,
                        span: door.span,
                        openness: 0.0,
                    },
                    interior,
                ));
            }
        }
    }
    commands.insert_resource(CabinLamps(lamp_uniform(&snapshot.rooms)));
    spawn_sea(&mut commands, &mut meshes, &sea, &clip.0);
    if let Some(island) = snapshot.island.as_ref() {
        spawn_island(&mut commands, &mut meshes, &mut standard_materials, island);
    }
    spawn_balconies(
        &mut commands,
        &mut meshes,
        &mut glass_materials,
        sky.daylight,
    );
    spawned.0 = true;
}

fn sync_visible_crew(
    mut commands: Commands,
    live: Res<LiveWorld>,
    deck: Res<CurrentDeck>,
    spawned: Res<ShipSpawned>,
    asset_server: Res<AssetServer>,
    time: Res<Time>,
    bodies: Query<(Entity, &CrewBody)>,
) {
    if !spawned.0 {
        return;
    }
    let Some(snapshot) = live.snapshot.as_ref() else {
        return;
    };
    let mut present = HashSet::new();
    for (entity, body) in &bodies {
        if body.deck as usize != deck.0 {
            commands.entity(entity).despawn();
        } else {
            present.insert(body.id);
        }
    }
    let now = time.elapsed_secs();
    for crew in snapshot
        .crew
        .iter()
        .filter(|crew| crew.deck as usize == deck.0)
    {
        if present.contains(&crew.id) {
            continue;
        }
        let pos = crew_pos(crew);
        let model = CREW_MODELS[crew.id as usize % CREW_MODELS.len()];
        commands.spawn((
            SceneRoot(asset_server.load(GltfAssetLabel::Scene(0).from_asset(model))),
            crew_stand_transform(pos, pos, pos),
            CrewBody {
                id: crew.id,
                from: pos,
                to: pos,
                started: now,
                deck: crew.deck,
            },
            Name::new(crew.name.clone()),
        ));
    }
}

fn spawn_sea(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    sea: &Handle<SeaMaterial>,
    clip: &Handle<ShipClipMaterial>,
) {
    let outline = deck_hull(0).outlines.into_iter().next().unwrap_or_default();
    let ring: Vec<[f32; 2]> = outline.iter().map(|point| [point.x, point.y]).collect();
    if let Some(mesh) = sea_skirt_mesh(&ring) {
        commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(clip.clone()),
            DeckPart {
                deck: 0,
                layer: DeckLayer::Shell,
            },
        ));
    }
    commands.spawn((
        Mesh3d(meshes.add(sea_mesh(0.0))),
        MeshMaterial3d(sea.clone()),
        SeaSurface,
    ));
    commands.spawn((
        Mesh3d(meshes.add(far_sea_mesh())),
        MeshMaterial3d(sea.clone()),
    ));
}

fn spawn_balconies(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    glass_materials: &mut Assets<GlassMaterial>,
    daylight: f32,
) {
    let mut decks = Vec::new();
    for deck in 5u8..=14 {
        let floor = f32::from(deck) * DECK_HEIGHT_M + FLOOR_THICKNESS_M;
        for outline in deck_hull(usize::from(deck)).outlines {
            decks.push((floor, outline));
        }
    }
    let Some(mesh) = balcony_glass_mesh(&decks) else {
        return;
    };
    let handle = glass_materials.add(glass_material(daylight));
    commands.insert_resource(SharedGlassMaterial(handle.clone()));
    commands.spawn((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(handle),
        DeckPart {
            deck: 5,
            layer: DeckLayer::Shell,
        },
    ));
}

fn sync_crew(time: Res<Time>, live: Res<LiveWorld>, mut crew: Query<&mut CrewBody>) {
    if !live.is_changed() {
        return;
    }
    let Some(snapshot) = live.snapshot.as_ref() else {
        return;
    };
    let now = time.elapsed_secs();
    let by_id: HashMap<u32, &CrewView> = snapshot.crew.iter().map(|crew| (crew.id, crew)).collect();
    for mut body in &mut crew {
        let Some(view) = by_id.get(&body.id).copied() else {
            continue;
        };
        let next = crew_pos(view);
        if view.deck != body.deck {
            body.from = next;
        } else {
            body.from = sample_crew(&body, now);
        }
        body.to = next;
        body.deck = view.deck;
        body.started = now;
    }
}

fn animate_doors(
    time: Res<Time>,
    crew: Query<&CrewBody>,
    mut doors: Query<(&mut DoorLeaf, &mut Transform)>,
) {
    let now = time.elapsed_secs();
    let walking: Vec<Passing> = crew
        .iter()
        .map(|body| {
            let pos = sample_crew(body, now);
            Passing {
                deck: body.deck,
                from: [body.from.x, body.from.y],
                to: [body.to.x, body.to.y],
                pos: [pos.x, pos.y],
            }
        })
        .collect();
    let blend = 1.0 - (-5.0 * time.delta_secs()).exp();
    for (mut door, mut transform) in &mut doors {
        let open = walking.iter().any(|crew| {
            crew.deck == door.deck
                && (near_span(crew.pos, door.span) < 1.35
                    || (segment_crosses_span(crew.from, crew.to, door.span)
                        && near_span(crew.pos, door.span) < 5.5))
        });
        let target = if open { 1.0 } else { 0.0 };
        door.openness += (target - door.openness) * blend;
        if (door.openness - target).abs() < 0.001 {
            door.openness = target;
        }
        transform.rotation = Quat::from_rotation_z(door.yaw + door.openness * door.swing);
    }
}

struct Passing {
    deck: u8,
    from: [f32; 2],
    to: [f32; 2],
    pos: [f32; 2],
}

fn near_span(point: [f32; 2], span: EdgeSpan) -> f32 {
    let abx = span.end[0] - span.start[0];
    let aby = span.end[1] - span.start[1];
    let len2 = abx * abx + aby * aby;
    if len2 < 1e-6 {
        return (point[0] - span.start[0]).hypot(point[1] - span.start[1]);
    }
    let t = (((point[0] - span.start[0]) * abx + (point[1] - span.start[1]) * aby) / len2)
        .clamp(0.0, 1.0);
    let x = span.start[0] + abx * t;
    let y = span.start[1] + aby * t;
    (point[0] - x).hypot(point[1] - y)
}

fn animate_crew(
    time: Res<Time>,
    deck: Res<CurrentDeck>,
    mut crew: Query<(&CrewBody, &mut Transform, &mut Visibility)>,
) {
    let now = time.elapsed_secs();
    for (body, mut transform, mut visibility) in &mut crew {
        let pos = sample_crew(body, now);
        *transform = crew_stand_transform(pos, body.from, body.to);
        let next = deck_visibility(
            DeckPart {
                deck: body.deck,
                layer: DeckLayer::Interior,
            },
            deck.0,
        );
        if *visibility != next {
            *visibility = next;
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "plan view needs the current deck so an island camera can snap back to the ship"
)]
fn camera_controls(
    time: Res<Time>,
    actions: Query<&ActionState<ViewerAction>>,
    goto: Res<GotoPalette>,
    mut scroll: MessageReader<MouseWheel>,
    mut motion: MessageReader<MouseMotion>,
    mut rig: ResMut<CameraRig>,
    mut plan: ResMut<PlanView>,
    deck: Res<CurrentDeck>,
) {
    if goto.open {
        for _ in scroll.read() {}
        for _ in motion.read() {}
        return;
    }
    let Ok(action) = actions.single() else {
        return;
    };
    if action.just_pressed(&ViewerAction::Plan) {
        plan.enabled = !plan.enabled;
        if plan.enabled && rig.island_framing {
            let ship = CameraRig::default_for_deck(deck.0);
            rig.target = ship.target;
            rig.restore_ship_view(deck.0);
        }
    }
    let dt = time.delta_secs();
    let pan = action.axis_pair(&ViewerAction::Pan);
    let (right, forward) = if plan.enabled {
        (Vec3::X, Vec3::Y)
    } else {
        pan_basis(&rig)
    };
    let distance = if plan.enabled {
        CAM_DEFAULT_DISTANCE_M
    } else {
        rig.distance
    };
    rig.target += keyboard_pan_delta(pan, dt, right, forward, distance);

    let mut scroll_y = 0.0;
    for event in scroll.read() {
        scroll_y += match event.unit {
            MouseScrollUnit::Line => event.y,
            MouseScrollUnit::Pixel => event.y * 0.015,
        };
    }
    let zoom_factor = 1.0 - scroll_y * CAMERA_SCROLL_ZOOM_FACTOR;

    if plan.enabled {
        let dolly = action.clamped_value(&ViewerAction::Dolly);
        plan.scale = (plan.scale * zoom_factor * (1.0 + dolly * dt)).clamp(0.18, 4.5);
        for _ in motion.read() {}
    } else {
        rig.yaw += action.clamped_value(&ViewerAction::OrbitYaw) * CAMERA_YAW_SPEED_RAD_S * dt;
        // R looks from higher up. F lowers that angle. C raises the target and V lowers it.
        rig.pitch = (rig.pitch
            + action.clamped_value(&ViewerAction::Pitch) * CAMERA_PITCH_SPEED_RAD_S * dt)
            .clamp(CAM_PITCH_MIN, CAM_PITCH_MAX);
        rig.target.z += action.clamped_value(&ViewerAction::Lift) * CAMERA_VERTICAL_SPEED_M_S * dt;
        rig.distance = (rig.distance
            + action.clamped_value(&ViewerAction::Dolly) * CAMERA_DOLLY_SPEED_M_S * dt)
            .clamp(CAM_MIN_DISTANCE_M, CAM_MAX_DISTANCE_M);
        rig.distance = (rig.distance * zoom_factor).clamp(CAM_MIN_DISTANCE_M, CAM_MAX_DISTANCE_M);

        let orbiting = action.pressed(&ViewerAction::OrbitDrag);
        let panning = action.pressed(&ViewerAction::PanDrag);
        if orbiting {
            for event in motion.read() {
                rig.yaw -= event.delta.x * CAMERA_MOUSE_ORBIT_SENS;
                rig.pitch = (rig.pitch - event.delta.y * CAMERA_MOUSE_ORBIT_SENS)
                    .clamp(CAM_PITCH_MIN, CAM_PITCH_MAX);
            }
        } else if panning {
            let (right, forward) = pan_basis(&rig);
            let scale = rig.distance * CAMERA_MOUSE_PAN_SENS;
            for event in motion.read() {
                rig.target += right * -event.delta.x * scale + forward * event.delta.y * scale;
            }
        } else {
            for _ in motion.read() {}
        }
    }
}

fn perspective_projection() -> Projection {
    Projection::Perspective(PerspectiveProjection {
        far: PERSPECTIVE_FAR_M,
        ..default()
    })
}

fn apply_camera(
    rig: Res<CameraRig>,
    plan: Res<PlanView>,
    deck: Res<CurrentDeck>,
    mut cameras: Query<(&mut Transform, &mut Projection), With<GameCamera3d>>,
) {
    let deck_z = deck.0 as f32 * DECK_HEIGHT_M;
    for (mut transform, mut projection) in &mut cameras {
        if plan.enabled {
            // Fixed above the sea. Page Up / Page Down change the cut, not this height.
            // Orthographic scale does not depend on distance, so the plan stays framed.
            let eye_z = plan_camera_z();
            *projection = Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical {
                    viewport_height: SHIP_BEAM_M * 1.25,
                },
                scale: plan.scale,
                near: 0.05,
                far: eye_z + 16.0,
                ..OrthographicProjection::default_3d()
            });
            let eye = Vec3::new(rig.target.x, rig.target.y, eye_z);
            *transform = Transform::from_translation(eye)
                .looking_at(Vec3::new(rig.target.x, rig.target.y, deck_z), Vec3::Y);
        } else if !projection.is_perspective() {
            *projection = perspective_projection();
            *transform = rig_transform(&rig);
        } else {
            *transform = rig_transform(&rig);
        }
    }
}

fn deck_and_keymap(
    actions: Query<&ActionState<ViewerAction>>,
    goto: Res<GotoPalette>,
    mut deck: ResMut<CurrentDeck>,
    mut keymap: ResMut<KeymapOpen>,
    mut panels: Query<&mut Node, With<KeymapPanel>>,
) {
    let Ok(action) = actions.single() else {
        return;
    };
    if !goto.open {
        // The cut moves with the deck. The camera target stays where the player left it.
        if action.just_pressed(&ViewerAction::DeckUp) {
            if let Some(next) = stepped_deck(deck.0, true) {
                deck.0 = next;
            }
        }
        if action.just_pressed(&ViewerAction::DeckDown) {
            if let Some(next) = stepped_deck(deck.0, false) {
                deck.0 = next;
            }
        }
        if action.just_pressed(&ViewerAction::Keymap) || action.just_pressed(&ViewerAction::Help) {
            keymap.0 = !keymap.0;
        }
    }
    let display = if keymap.0 {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut panels {
        node.display = display;
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "goto needs the plan flag so an island jump does not leave the ship plan"
)]
fn goto_palette(
    actions: Query<&ActionState<ViewerAction>>,
    live: Res<LiveWorld>,
    keys: Res<ButtonInput<KeyCode>>,
    mut typed: MessageReader<KeyboardInput>,
    mut palette: ResMut<GotoPalette>,
    mut rig: ResMut<CameraRig>,
    mut deck: ResMut<CurrentDeck>,
    plan: Res<PlanView>,
) {
    let Ok(action) = actions.single() else {
        return;
    };
    if !palette.open {
        typed.clear();
        if action.just_pressed(&ViewerAction::Goto) {
            palette.open_with(locations_for_world(live.snapshot.as_ref()));
        }
        return;
    }

    if live.snapshot.is_some() {
        palette.refresh_locations(locations_for_world(live.snapshot.as_ref()));
    }

    if keys.just_pressed(KeyCode::Escape) {
        typed.clear();
        palette.close();
        return;
    }
    if keys.just_pressed(KeyCode::ArrowDown) {
        let last = palette.suggestions().len().saturating_sub(1);
        palette.selected = (palette.selected + 1).min(last);
    }
    if keys.just_pressed(KeyCode::ArrowUp) {
        palette.selected = palette.selected.saturating_sub(1);
    }
    if keys.just_pressed(KeyCode::Backspace) {
        palette.query.pop();
        palette.selected = 0;
    }

    for event in typed.read() {
        if event.state != ButtonState::Pressed || event.repeat {
            continue;
        }
        if event.key_code == KeyCode::Enter {
            continue;
        }
        let mut typed_any = false;
        if let Some(text) = event.text.as_ref() {
            for ch in text.chars().filter(|ch| !ch.is_control()) {
                palette.query.push(ch);
                typed_any = true;
            }
        } else if let Some(ch) = typed_char(event.key_code) {
            palette.query.push(ch);
            typed_any = true;
        }
        if typed_any {
            palette.selected = 0;
        }
    }

    if keys.just_pressed(KeyCode::Enter) {
        if let Some(location) = palette.chosen() {
            apply_goto(&mut rig, &mut deck, &location, plan.enabled);
            palette.close();
        }
    }
}

fn apply_goto(rig: &mut CameraRig, deck: &mut CurrentDeck, location: &GotoLocation, plan: bool) {
    if location.name.starts_with("Island") {
        if plan {
            return;
        }
        rig.target = location.target;
        deck.0 = location.deck;
        rig.distance = CAM_ISLAND_DISTANCE_M;
        rig.pitch = CAM_ISLAND_PITCH;
        rig.island_framing = true;
        return;
    }
    rig.target = location.target;
    deck.0 = location.deck;
    if rig.island_framing {
        rig.restore_ship_view(location.deck);
    }
}

fn camera_on_island(target: Vec3, island: Option<&sim::IslandView>) -> bool {
    let Some(island) = island else {
        return false;
    };
    let x0 = island.origin_x_m as f32;
    let y0 = island.origin_y_m as f32;
    let side = island.side_m as f32;
    target.x >= x0 && target.x <= x0 + side && target.y >= y0 && target.y <= y0 + side
}

fn sync_goto_panel(
    palette: Res<GotoPalette>,
    mut panels: Query<&mut Node, With<GotoPanel>>,
    mut query_text: Query<&mut Text, (With<GotoQueryText>, Without<GotoSuggestionsText>)>,
    mut suggestion_text: Query<&mut Text, (With<GotoSuggestionsText>, Without<GotoQueryText>)>,
) {
    let display = if palette.open {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut panels {
        node.display = display;
    }
    if !palette.open {
        return;
    }
    let query_line = if palette.query.is_empty() {
        "Type a room or deck".to_string()
    } else {
        palette.query.clone()
    };
    for mut text in &mut query_text {
        if text.0 != query_line {
            text.0 = query_line.clone();
        }
    }
    let suggestions = palette.suggestions();
    let visible = palette.visible_suggestions();
    let window_start = palette
        .selected
        .min(suggestions.len().saturating_sub(1))
        .saturating_sub(visible.len().saturating_sub(1));
    let mut lines = String::new();
    if suggestions.is_empty() {
        lines.push_str("No matching location");
    } else {
        for (offset, location) in visible.iter().enumerate() {
            let mark = if window_start + offset == palette.selected {
                ">"
            } else {
                " "
            };
            lines.push_str(&format!("{mark} {}\n", location.label));
        }
        lines.push_str("Enter moves the camera. Esc closes.");
    }
    for mut text in &mut suggestion_text {
        if text.0 != lines {
            text.0 = lines.clone();
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the beacon flash reads the camera target and skips T while goto is open"
)]
fn target_beacon(
    time: Res<Time>,
    actions: Query<&ActionState<ViewerAction>>,
    goto: Res<GotoPalette>,
    rig: Res<CameraRig>,
    mut active: ResMut<ActiveBeacon>,
    bulb: Option<Res<BeaconBulb>>,
    mut commands: Commands,
    mut beacons: Query<(Entity, &mut Transform), With<TargetBeacon>>,
) {
    let pressed = !goto.open
        && actions
            .single()
            .is_ok_and(|action| action.just_pressed(&ViewerAction::Beacon));
    if pressed {
        active.position = rig.target;
        active.remaining = TARGET_BEACON_SECONDS;
    } else if active.remaining > 0.0 {
        active.remaining -= time.delta_secs();
    }

    let show = active.remaining > 0.0;
    let at = active.position;
    let mut found = false;
    for (entity, mut transform) in &mut beacons {
        if show && !found {
            transform.translation = at;
            found = true;
        } else {
            commands.entity(entity).despawn();
        }
    }
    if show && !found {
        let mut spawned = commands.spawn((
            TargetBeacon,
            Transform::from_translation(at),
            beacon_point_light(),
        ));
        if let Some(bulb) = bulb {
            spawned.insert((
                Mesh3d(bulb.mesh.clone()),
                MeshMaterial3d(bulb.material.clone()),
            ));
        }
    }
}

fn beacon_point_light() -> PointLight {
    PointLight {
        color: Color::srgb(1.0, 0.02, 0.01),
        intensity: 3_000_000.0,
        range: TARGET_BEACON_RADIUS_M * 2.0,
        shadows_enabled: false,
        ..default()
    }
}

/// `.xyz` is the target. `.w` is the radius while the flash is running, otherwise zero.
fn beacon_uniform(position: Vec3, remaining: f32) -> Vec4 {
    if remaining > 0.0 {
        Vec4::new(position.x, position.y, position.z, TARGET_BEACON_RADIUS_M)
    } else {
        Vec4::ZERO
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the shadow grid is rebuilt here when the sun direction changes"
)]
fn sync_clip(
    deck: Res<CurrentDeck>,
    active: Res<ActiveBeacon>,
    shared: Option<Res<SharedClipMaterial>>,
    glass: Option<Res<SharedGlassMaterial>>,
    cabin_lamps: Option<Res<CabinLamps>>,
    mut shadow_sun: ResMut<ShadowSun>,
    mut materials: ResMut<Assets<ShipClipMaterial>>,
    mut glass_materials: ResMut<Assets<GlassMaterial>>,
    mut images: ResMut<Assets<Image>>,
    lights: Query<&Transform, With<DirectionalLight>>,
    cameras: Query<&Transform, With<GameCamera3d>>,
    live: Res<LiveWorld>,
) {
    let cut = cut_z(deck.0);
    if let Some(glass) = &glass {
        if let Some(pane) = glass_materials.get_mut(&glass.0) {
            pane.clip.x = cut;
        }
    }
    let Some(shared) = shared else {
        return;
    };
    let Some(material) = materials.get(&shared.0) else {
        return;
    };
    let mut clip_data = material.clip_data;
    clip_data.x = cut;
    let sun = if let Ok(light) = lights.single() {
        sun_uniform(light.rotation, florida_daylight(florida_unix(&live)))
    } else {
        material.sun
    };
    let eye = if let Ok(camera) = cameras.single() {
        eye_uniform(camera.translation)
    } else {
        material.eye
    };
    let lamps = cabin_lamps
        .as_ref()
        .map(|cabin_lamps| cabin_lamps.0)
        .unwrap_or([Vec4::ZERO; LAMP_LIMIT]);
    let beacon = beacon_uniform(active.position, active.remaining);
    let sun_dir = sun.truncate();
    let sun_moved = sun_dir.distance(shadow_sun.0) > 1e-3;
    if clip_data == material.clip_data
        && sun == material.sun
        && eye == material.eye
        && lamps == material.lamps
        && beacon == material.beacon
        && !sun_moved
    {
        return;
    }
    let rebuilt = sun_moved.then(|| shadow_field(sun_dir));
    let Some(material) = materials.get_mut(&shared.0) else {
        return;
    };
    material.clip_data = clip_data;
    material.sun = sun;
    material.eye = eye;
    material.lamps = lamps;
    material.beacon = beacon;
    material.fog = sky_fog_lit(florida_daylight(florida_unix(&live)));
    material.plan_size = deck_plan_size(SHIP_LENGTH_M, SHIP_BEAM_M);
    if let Some(rebuilt) = rebuilt {
        let handle = material.shadow_grid.clone();
        material.shadow_domain = rebuilt.domain;
        if let Some(image) = images.get_mut(&handle) {
            *image = rebuilt.image;
        }
        shadow_sun.0 = sun_dir;
    }
}

fn sun_light_rotation() -> Quat {
    Quat::from_euler(EulerRot::XYZ, -0.9, 0.4, 0.0)
}

fn live_sun_rotation(unix: i64) -> Quat {
    let elevation_deg = florida_sun_elevation_deg(unix);
    // Below the horizon the directional light would shine up through the hull.
    // Keep a dim sky light from above instead.
    let elevation = if elevation_deg > 0.0 {
        elevation_deg
    } else {
        40.0
    }
    .to_radians();
    let azimuth = florida_sun_azimuth_deg(unix).to_radians();
    let to_sun = Vec3::new(
        elevation.cos() * azimuth.sin(),
        elevation.cos() * azimuth.cos(),
        elevation.sin(),
    )
    .normalize_or_zero();
    if to_sun.length_squared() < 1e-6 {
        return sun_light_rotation();
    }
    Transform::IDENTITY.looking_to(-to_sun, Vec3::Z).rotation
}

#[allow(
    clippy::too_many_arguments,
    reason = "the Florida cycle updates sky, sun, glass, and sea together"
)]
fn sync_florida_cycle(
    mut sky: ResMut<FloridaSky>,
    sky_image: Option<Res<SkyImage>>,
    mut images: ResMut<Assets<Image>>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut clear: ResMut<ClearColor>,
    mut lights: Query<(&mut DirectionalLight, &mut Transform)>,
    glass: Option<Res<SharedGlassMaterial>>,
    mut glass_materials: ResMut<Assets<GlassMaterial>>,
    sea: Option<Res<SharedSeaMaterial>>,
    mut sea_materials: ResMut<Assets<SeaMaterial>>,
    live: Res<LiveWorld>,
) {
    let unix = florida_unix(&live);
    let next = FloridaSky::from_unix(unix);
    let changed = (next.daylight - sky.daylight).abs() > 0.01 || next.unix / 60 != sky.unix / 60;
    *sky = next;
    if !changed {
        return;
    }
    ambient.brightness = 80.0 + 200.0 * next.daylight;
    let night = 1.0 - next.daylight;
    clear.0 = Color::srgb(
        0.55 * next.daylight + 0.03 * night,
        0.72 * next.daylight + 0.04 * night,
        0.84 * next.daylight + 0.10 * night,
    );
    if let Ok((mut light, mut transform)) = lights.single_mut() {
        light.illuminance = 400.0 + 13600.0 * next.daylight;
        transform.rotation = live_sun_rotation(unix);
    }
    if let Some(sky_image) = sky_image {
        if let Some(image) = images.get_mut(&sky_image.0) {
            *image = sky_cubemap_image_lit(next.daylight);
        }
    }
    if let Some(glass) = glass {
        if let Some(material) = glass_materials.get_mut(&glass.0) {
            material.horizon = linear_sky(0.0, next.daylight);
            material.zenith = linear_sky(1.0, next.daylight);
        }
    }
    if let Some(sea) = sea {
        if let Some(material) = sea_materials.get_mut(&sea.0) {
            material.fog = sky_fog_lit(next.daylight);
            material.sun.w = SUN_DIFFUSE_GAIN * next.daylight;
        }
    }
}

/// Directional lights emit along local -Z. Daylight comes from local +Z.
fn to_sun_direction(rotation: Quat) -> Vec3 {
    Transform::from_rotation(rotation).back().as_vec3()
}

fn sun_uniform(rotation: Quat, daylight: f32) -> Vec4 {
    let to_sun = to_sun_direction(rotation);
    Vec4::new(
        to_sun.x,
        to_sun.y,
        to_sun.z,
        SUN_DIFFUSE_GAIN * daylight.clamp(0.0, 1.0),
    )
}

fn eye_uniform(position: Vec3) -> Vec4 {
    Vec4::new(position.x, position.y, position.z, SUN_SPECULAR_GAIN)
}

fn update_hud(
    live: Res<LiveWorld>,
    deck: Res<CurrentDeck>,
    plan: Res<PlanView>,
    rig: Res<CameraRig>,
    mut status: Query<&mut Text, With<StatusText>>,
) {
    let line = status_line(&live, deck.0, plan.enabled, rig.target);
    for mut text in &mut status {
        if text.0 != line {
            text.0 = line.clone();
        }
    }
}

fn hover_room(
    live: Res<LiveWorld>,
    deck: Res<CurrentDeck>,
    windows: Query<&Window>,
    cameras: Query<(&Camera, &GlobalTransform), With<GameCamera3d>>,
    mut hover: Query<&mut Text, With<HoverText>>,
) {
    let line = hover_line(&live, deck.0, &windows, &cameras);
    for mut text in &mut hover {
        if text.0 != line {
            text.0 = line.clone();
        }
    }
}

fn status_line(live: &LiveWorld, deck: usize, plan: bool, target: Vec3) -> String {
    let clock = florida_clock(live);
    let view = if plan { "plan" } else { "orbit" };
    if let Some(reason) = live.unavailable.as_ref() {
        return format!("{clock}  ·  world unavailable  ·  {reason}");
    }
    let Some(snapshot) = live.snapshot.as_ref() else {
        let deck_name = DECK_NAMES.get(deck).copied().unwrap_or("Deck");
        let state = if live.ever_connected {
            "reconnecting"
        } else {
            "connecting"
        };
        return format!(
            "{clock}  ·  {state}  ·  {deck_name}  ·  {view}  ·  P plan  ·  K keymap  ·  H help  ·  G goto"
        );
    };
    let place = if camera_on_island(target, snapshot.island.as_ref()) {
        "Island"
    } else {
        DECK_NAMES.get(deck).copied().unwrap_or("Deck")
    };
    let totals = &snapshot.totals;
    format!(
        "{clock} · {place} · {view} · {} aboard · {} island · food {:.0}d · water {:.0}d\n${:.0} · tender {:.1}d · iron {:.0} kg · power {:.0}/{:.0} kWh/min · {:.1}°C · waste {:.0} L · scarce {:.2} · labor {:.0}h · LNG {:.0} kg · P plan · H help · G goto",
        totals.crew,
        totals.island_living,
        totals.food_days,
        totals.water_days,
        totals.cash_usd,
        totals.tender_days,
        totals.warehouse_iron_kg,
        snapshot.power.supply_kwh,
        snapshot.power.demand_kwh,
        totals.cabin_temp_c,
        totals.wastewater_l,
        totals.scarcity_index,
        totals.labor_hours,
        totals.lng_kg
    )
}

fn hover_line(
    live: &LiveWorld,
    deck: usize,
    windows: &Query<&Window>,
    cameras: &Query<(&Camera, &GlobalTransform), With<GameCamera3d>>,
) -> String {
    let Some(snapshot) = live.snapshot.as_ref() else {
        return "Hover a room".to_string();
    };
    let Some(hit) = cursor_on_deck(deck, windows, cameras) else {
        return format!("Deck {} — hover a room", deck_label(deck));
    };
    if camera_on_island(Vec3::new(hit.x, hit.y, 0.0), snapshot.island.as_ref()) {
        return format!("Island — open ground ({:.0}, {:.0}) m", hit.x, hit.y);
    }
    let Some(room) = snapshot
        .rooms
        .iter()
        .find(|room| room.deck as usize == deck && point_in_room(&room.polygon, hit.x, hit.y))
    else {
        return format!(
            "{} — open deck ({:.0}, {:.0}) m",
            deck_label(deck),
            hit.x,
            hit.y
        );
    };
    let stocks: Vec<String> = snapshot
        .stocks
        .iter()
        .filter(|stock| stock.room_id == room.id && stock.qty > 0.05)
        .take(4)
        .map(|stock| {
            let usd = sim::unit_price_usd(stock.good);
            if usd > 0.0 {
                format!("{} {:.0} ${:.2}", stock.good.label(), stock.qty, usd)
            } else {
                format!("{} {:.0}", stock.good.label(), stock.qty)
            }
        })
        .collect();
    let people: Vec<&str> = snapshot
        .crew
        .iter()
        .filter(|crew| crew.room_id == room.id)
        .take(4)
        .map(|crew| crew.name.as_str())
        .collect();
    let stock_text = if stocks.is_empty() {
        "empty".to_string()
    } else {
        stocks.join(", ")
    };
    let people_text = if people.is_empty() {
        "nobody here".to_string()
    } else {
        people.join(", ")
    };
    let contents = contents_label(room.kind);
    let kind = if contents.is_empty() {
        room.kind.label().to_string()
    } else {
        format!("{} · {contents}", room.kind.label())
    };
    format!("{} — {kind} — {stock_text} — {people_text}", room.name)
}

fn cursor_on_deck(
    deck: usize,
    windows: &Query<&Window>,
    cameras: &Query<(&Camera, &GlobalTransform), With<GameCamera3d>>,
) -> Option<Vec2> {
    let window = windows.iter().next()?;
    let cursor = window.cursor_position()?;
    let (camera, transform) = cameras.iter().next()?;
    let ray = camera.viewport_to_world(transform, cursor).ok()?;
    let plane_z = deck as f32 * DECK_HEIGHT_M + FLOOR_THICKNESS_M;
    let direction = ray.direction.as_vec3();
    if direction.z.abs() < 1e-5 {
        return None;
    }
    let t = (plane_z - ray.origin.z) / direction.z;
    if t < 0.0 {
        return None;
    }
    let hit = ray.origin + direction * t;
    Some(Vec2::new(hit.x, hit.y))
}

fn point_in_room(polygon: &[[f32; 2]], x: f32, y: f32) -> bool {
    let hull: Vec<Vec2> = polygon
        .iter()
        .map(|point| Vec2::new(point[0], point[1]))
        .collect();
    point_in_polygon(Vec2::new(x, y), &hull)
}

fn spawn_hull(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    clip: &Handle<ShipClipMaterial>,
    deck: usize,
    deck_z: f32,
) {
    let hull = deck_hull(deck);
    let outlines: Vec<Vec<[f32; 2]>> = hull
        .outlines
        .iter()
        .map(|ring| ring.iter().map(|point| [point.x, point.y]).collect())
        .collect();
    let holes: Vec<Vec<[f32; 2]>> = hull
        .holes
        .iter()
        .map(|ring| ring.iter().map(|point| [point.x, point.y]).collect())
        .collect();
    let floor_top = deck_z + FLOOR_THICKNESS_M;
    let deck_u8 = deck as u8;
    let no_holes: &[Vec<[f32; 2]>] = &[];
    let plate_holes = if outlines.len() == 1 {
        holes.as_slice()
    } else {
        no_holes
    };
    for outline in &outlines {
        spawn_plate(
            commands,
            meshes,
            clip,
            outline,
            plate_holes,
            floor_top - 0.12,
            DeckPart {
                deck: deck_u8,
                layer: DeckLayer::Shell,
            },
        );
        spawn_plate(
            commands,
            meshes,
            clip,
            outline,
            plate_holes,
            lid_center_z(floor_top),
            DeckPart {
                deck: deck_u8,
                layer: DeckLayer::Lid,
            },
        );
    }
    spawn_band(
        commands,
        meshes,
        clip,
        ship_bulwark_mesh(&outlines, 0.0, 0.62, 0.8, [0.14, 0.17, 0.22, 1.0]),
        floor_top,
        DeckPart {
            deck: deck_u8,
            layer: DeckLayer::Shell,
        },
    );
    spawn_band(
        commands,
        meshes,
        clip,
        ship_bulwark_mesh(&outlines, 0.62, SHELL_TOP_M, 0.55, [0.90, 0.92, 0.94, 1.0]),
        floor_top,
        DeckPart {
            deck: deck_u8,
            layer: DeckLayer::Shell,
        },
    );
    if !holes.is_empty() {
        spawn_band(
            commands,
            meshes,
            clip,
            ship_bulwark_mesh(&holes, 0.0, 1.1, 0.28, [0.68, 0.80, 0.76, 1.0]),
            floor_top,
            DeckPart {
                deck: deck_u8,
                layer: DeckLayer::Shell,
            },
        );
    }
}

fn spawn_plate(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    clip: &Handle<ShipClipMaterial>,
    outline: &[[f32; 2]],
    holes: &[Vec<[f32; 2]>],
    center_z: f32,
    part: DeckPart,
) {
    if let Some(mesh) = ship_hull_plate(outline, holes) {
        spawn_layer(
            commands,
            meshes,
            clip,
            mesh,
            Transform::from_xyz(0.0, 0.0, center_z),
            part,
        );
    }
}

fn spawn_band(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    clip: &Handle<ShipClipMaterial>,
    mesh: Option<Mesh>,
    floor_top: f32,
    part: DeckPart,
) {
    if let Some(mesh) = mesh {
        spawn_layer(
            commands,
            meshes,
            clip,
            mesh,
            Transform::from_xyz(0.0, 0.0, floor_top),
            part,
        );
    }
}

fn spawn_layer(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    clip: &Handle<ShipClipMaterial>,
    mesh: Mesh,
    transform: Transform,
    part: DeckPart,
) {
    commands.spawn((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(clip.clone()),
        transform,
        part,
    ));
}

fn floor_openings(deck: usize, polygon: &[Vec2]) -> Vec<Vec<Vec2>> {
    deck_hull(deck)
        .holes
        .into_iter()
        .filter(|hole| {
            let count = hole.len() as f32;
            let center = Vec2::new(
                hole.iter().map(|point| point.x).sum::<f32>() / count,
                hole.iter().map(|point| point.y).sum::<f32>() / count,
            );
            point_in_polygon(center, polygon)
        })
        .collect()
}

fn deck_floor_mesh(rooms: &[&RoomView]) -> Option<Mesh> {
    let mut parts = Vec::new();
    for room in rooms {
        let polygon: Vec<Vec2> = room
            .polygon
            .iter()
            .map(|point| Vec2::new(point[0], point[1]))
            .collect();
        let mesh = tint_mesh(
            extruded_polygon_deck_mesh(
                &polygon,
                &floor_openings(room.deck as usize, &polygon),
                FLOOR_THICKNESS_M,
                SHIP_LENGTH_M,
                SHIP_BEAM_M,
            ),
            room.kind.color_rgba(),
        );
        parts.push(mesh);
    }
    merge_meshes(parts)
}

fn deck_wall_mesh(snapshot: &WorldSnapshot, deck: u8) -> Option<Mesh> {
    let on_deck: Vec<&RoomView> = snapshot
        .rooms
        .iter()
        .filter(|room| room.deck == deck)
        .collect();
    let rooms: Vec<&RoomView> = on_deck
        .iter()
        .copied()
        .filter(|room| room.kind != RoomKind::Corridor)
        .collect();
    if rooms.is_empty() {
        return None;
    }
    let mut parts = MeshParts::default();
    for room in &rooms {
        let color = room.kind.color_rgba();
        let polygon = &room.polygon;
        for index in 0..polygon.len() {
            let start = polygon[index];
            let end = polygon[(index + 1) % polygon.len()];
            for (a, b) in wall_segments(start, end, &on_deck, room.id) {
                push_wall(&mut parts, a, b, color);
            }
        }
    }
    if parts.indices.is_empty() {
        None
    } else {
        Some(parts.into_mesh())
    }
}

#[derive(Default)]
struct MeshParts {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshParts {
    fn into_mesh(self) -> Mesh {
        mesh_from_parts(
            self.positions,
            self.normals,
            self.uvs,
            self.colors,
            self.indices,
        )
    }
}

fn wall_segments(
    start: [f32; 2],
    end: [f32; 2],
    rooms: &[&RoomView],
    self_id: u32,
) -> Vec<([f32; 2], [f32; 2])> {
    let vertical = (start[0] - end[0]).abs() < 0.3;
    let mut overlaps: Vec<(f32, f32)> = Vec::new();
    for room in rooms {
        if room.id == self_id {
            continue;
        }
        let polygon = &room.polygon;
        for index in 0..polygon.len() {
            let other_start = polygon[index];
            let other_end = polygon[(index + 1) % polygon.len()];
            if let Some(span) = shared_span(start, end, other_start, other_end, vertical) {
                overlaps.push(span);
            }
        }
    }
    if overlaps.is_empty() {
        return vec![(start, end)];
    }
    let (lo, hi) = overlaps
        .into_iter()
        .max_by(|left, right| {
            (left.1 - left.0)
                .partial_cmp(&(right.1 - right.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or((0.0, 0.0));
    let gap = opening_width(hi - lo);
    if hi - lo < 1.2 || gap < 0.8 {
        return vec![(start, end)];
    }
    let mid = (lo + hi) * 0.5;
    let gap_lo = mid - gap * 0.5;
    let gap_hi = mid + gap * 0.5;
    let mut parts = Vec::new();
    push_span(&mut parts, start, vertical, lo.min(gap_lo), gap_lo);
    push_span(&mut parts, start, vertical, gap_hi, hi.max(gap_hi));
    if parts.is_empty() {
        vec![(start, end)]
    } else {
        parts
    }
}

fn push_span(
    parts: &mut Vec<([f32; 2], [f32; 2])>,
    start: [f32; 2],
    vertical: bool,
    from: f32,
    to: f32,
) {
    if to - from < 0.4 {
        return;
    }
    if vertical {
        let x = start[0];
        parts.push(([x, from], [x, to]));
    } else {
        let y = start[1];
        parts.push(([from, y], [to, y]));
    }
}

fn shared_span(
    start: [f32; 2],
    end: [f32; 2],
    other_start: [f32; 2],
    other_end: [f32; 2],
    vertical: bool,
) -> Option<(f32, f32)> {
    if vertical {
        let other_vertical = (other_start[0] - other_end[0]).abs() < 0.3;
        if !other_vertical || (start[0] - other_start[0]).abs() > 0.8 {
            return None;
        }
        let a0 = start[1].min(end[1]);
        let a1 = start[1].max(end[1]);
        let b0 = other_start[1].min(other_end[1]);
        let b1 = other_start[1].max(other_end[1]);
        let lo = a0.max(b0);
        let hi = a1.min(b1);
        (hi - lo > 1.0).then_some((lo, hi))
    } else {
        let other_horizontal = (other_start[1] - other_end[1]).abs() < 0.3;
        if !other_horizontal || (start[1] - other_start[1]).abs() > 0.8 {
            return None;
        }
        let a0 = start[0].min(end[0]);
        let a1 = start[0].max(end[0]);
        let b0 = other_start[0].min(other_end[0]);
        let b1 = other_start[0].max(other_end[0]);
        let lo = a0.max(b0);
        let hi = a1.min(b1);
        (hi - lo > 1.0).then_some((lo, hi))
    }
}

fn push_wall(parts: &mut MeshParts, start: [f32; 2], end: [f32; 2], color: [f32; 4]) {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length = (dx * dx + dy * dy).sqrt();
    if length < 0.35 {
        return;
    }
    let tx = dx / length;
    let ty = dy / length;
    let nx = -ty;
    let ny = tx;
    let half = 0.09;
    let z1 = PARTITION_HEIGHT_M;
    let at = |along: f32, side: f32, z: f32| {
        [
            start[0] + tx * along + nx * side,
            start[1] + ty * along + ny * side,
            z,
        ]
    };
    // Top, then the two long faces and the two ends. Winding faces outward.
    push_quad(
        parts,
        [
            at(0.0, half, z1),
            at(0.0, -half, z1),
            at(length, -half, z1),
            at(length, half, z1),
        ],
        [0.0, 0.0, 1.0],
        color,
    );
    push_quad(
        parts,
        [
            at(0.0, half, 0.0),
            at(length, half, 0.0),
            at(length, half, z1),
            at(0.0, half, z1),
        ],
        [nx, ny, 0.0],
        color,
    );
    push_quad(
        parts,
        [
            at(length, -half, 0.0),
            at(0.0, -half, 0.0),
            at(0.0, -half, z1),
            at(length, -half, z1),
        ],
        [-nx, -ny, 0.0],
        color,
    );
    push_quad(
        parts,
        [
            at(0.0, -half, 0.0),
            at(0.0, half, 0.0),
            at(0.0, half, z1),
            at(0.0, -half, z1),
        ],
        [-tx, -ty, 0.0],
        color,
    );
    push_quad(
        parts,
        [
            at(length, half, 0.0),
            at(length, -half, 0.0),
            at(length, -half, z1),
            at(length, half, z1),
        ],
        [tx, ty, 0.0],
        color,
    );
}

fn push_quad(parts: &mut MeshParts, quad: [[f32; 3]; 4], normal: [f32; 3], color: [f32; 4]) {
    let base = parts.positions.len() as u32;
    for point in quad {
        parts.positions.push(point);
        parts.normals.push(normal);
        parts.uvs.push([0.0, 0.0]);
        parts.colors.push(color);
    }
    parts
        .indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn tint_mesh(mut mesh: Mesh, color: [f32; 4]) -> Mesh {
    if let Some(VertexAttributeValues::Float32x4(colors)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR)
    {
        for slot in colors.iter_mut() {
            *slot = color;
        }
    }
    mesh
}

fn merge_meshes(meshes: Vec<Mesh>) -> Option<Mesh> {
    let mut positions = Vec::<[f32; 3]>::new();
    let mut normals = Vec::<[f32; 3]>::new();
    let mut uvs = Vec::<[f32; 2]>::new();
    let mut colors = Vec::<[f32; 4]>::new();
    let mut indices = Vec::<u32>::new();
    for mesh in meshes {
        let base = positions.len() as u32;
        if let Some(VertexAttributeValues::Float32x3(values)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        {
            positions.extend(values);
        }
        if let Some(VertexAttributeValues::Float32x3(values)) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        {
            normals.extend(values);
        }
        if let Some(VertexAttributeValues::Float32x2(values)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        {
            uvs.extend(values);
        }
        if let Some(VertexAttributeValues::Float32x4(values)) =
            mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        {
            colors.extend(values);
        }
        if let Some(Indices::U32(values)) = mesh.indices() {
            indices.extend(values.iter().map(|index| index + base));
        }
    }
    if indices.is_empty() {
        None
    } else {
        Some(mesh_from_parts(positions, normals, uvs, colors, indices))
    }
}

fn mesh_from_parts(
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
) -> Mesh {
    Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

fn crew_pos(crew: &CrewView) -> Vec3 {
    Vec3::new(
        crew.x,
        crew.y,
        crew.deck as f32 * DECK_HEIGHT_M + FLOOR_THICKNESS_M + 0.05,
    )
}

/// Kenney figures are Y-up. The ship is Z-up, so idle crew need the same stand
/// as walking crew: local Y toward world Z.
fn crew_facing(from: Vec3, to: Vec3) -> Vec3 {
    let flat = Vec3::new(to.x - from.x, to.y - from.y, 0.0);
    if flat.length_squared() > 0.05 {
        flat.normalize()
    } else {
        Vec3::X
    }
}

fn crew_stand_transform(pos: Vec3, from: Vec3, to: Vec3) -> Transform {
    Transform::from_translation(pos)
        .with_scale(Vec3::splat(CREW_SCALE))
        .looking_to(crew_facing(from, to), Vec3::Z)
}

fn sample_crew(body: &CrewBody, now: f32) -> Vec3 {
    let t = ((now - body.started) / 60.0).clamp(0.0, 1.0);
    body.from.lerp(body.to, t)
}

fn cut_z(deck: usize) -> f32 {
    glass_cut_z(deck)
}

/// Centre of the closing plate, just under the top of the outer wall.
fn lid_center_z(floor_top: f32) -> f32 {
    floor_top + SHELL_TOP_M - HULL_PLATE_HALF_THICKNESS_M - LID_CLEARANCE_M
}

fn part_visible(layer: DeckLayer, deck: u8, open: usize) -> bool {
    match layer {
        DeckLayer::Shell => true,
        DeckLayer::Interior => deck as usize == open,
        DeckLayer::Lid => (deck as usize) < open,
    }
}

fn deck_visibility(part: DeckPart, open: usize) -> Visibility {
    if part_visible(part.layer, part.deck, open) {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

fn sync_deck_layers(deck: Res<CurrentDeck>, mut parts: Query<(&DeckPart, &mut Visibility)>) {
    for (part, mut visibility) in &mut parts {
        let next = deck_visibility(*part, deck.0);
        if *visibility != next {
            *visibility = next;
        }
    }
}

fn florida_unix(live: &LiveWorld) -> i64 {
    live.snapshot
        .as_ref()
        .map(|snapshot| snapshot.tick_unix)
        .unwrap_or_else(wall_unix)
}

fn florida_clock(live: &LiveWorld) -> String {
    format_unix_florida(florida_unix(live))
}

fn wall_unix() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() / 1000.0) as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(0))
            .unwrap_or(0)
    }
}

fn deck_label(deck: usize) -> &'static str {
    DECK_NAMES.get(deck).copied().unwrap_or("Deck")
}

fn rig_transform(rig: &CameraRig) -> Transform {
    let direction = dir_from_yaw_pitch(rig.yaw, rig.pitch);
    Transform::from_translation(rig.target + direction * rig.distance)
        .looking_at(rig.target, Vec3::Z)
}

fn dir_from_yaw_pitch(yaw: f32, pitch: f32) -> Vec3 {
    let cp = pitch.cos();
    Vec3::new(cp * yaw.cos(), cp * yaw.sin(), pitch.sin())
}

fn keyboard_pan_delta(pan: Vec2, dt: f32, right: Vec3, forward: Vec3, distance: f32) -> Vec3 {
    let speed = if distance > 800.0 {
        CAMERA_FAR_PAN_SPEED_M_S
    } else {
        CAMERA_PAN_SPEED_M_S
    };
    right * pan.x * speed * dt + forward * pan.y * speed * dt
}

/// Next deck index, or `None` when the press would move past an end deck.
fn stepped_deck(deck: usize, up: bool) -> Option<usize> {
    if up && deck + 1 < DECK_COUNT {
        Some(deck + 1)
    } else if !up && deck > 0 {
        Some(deck - 1)
    } else {
        None
    }
}

/// Plan camera height above the sea. Independent of the selected deck.
fn plan_camera_z() -> f32 {
    DECK_COUNT as f32 * DECK_HEIGHT_M + 24.0
}

fn pan_basis(rig: &CameraRig) -> (Vec3, Vec3) {
    let direction = dir_from_yaw_pitch(rig.yaw, rig.pitch);
    let forward = Vec3::new(direction.x, direction.y, 0.0);
    if forward.length_squared() < 1e-8 {
        return (Vec3::X, Vec3::Y);
    }
    let forward = forward.normalize();
    let right = Vec3::new(forward.y, -forward.x, 0.0);
    (right, forward)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sea::sea_rest_grid;
    use bevy::input::keyboard::Key;
    use bevy::input::InputPlugin;
    use bevy::time::{TimeUpdateStrategy, Virtual};
    use std::time::Duration;

    const HELD_KEYS: [KeyCode; 13] = [
        KeyCode::KeyW,
        KeyCode::KeyA,
        KeyCode::KeyS,
        KeyCode::KeyD,
        KeyCode::KeyQ,
        KeyCode::KeyE,
        KeyCode::KeyR,
        KeyCode::KeyF,
        KeyCode::KeyC,
        KeyCode::KeyV,
        KeyCode::KeyT,
        KeyCode::PageUp,
        KeyCode::PageDown,
    ];

    fn camera_app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            InputPlugin,
            InputManagerPlugin::<ViewerAction>::default(),
        ));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(1)));
        app.insert_resource(CameraRig::default_for_deck(6));
        app.insert_resource(CurrentDeck(6));
        app.insert_resource(KeymapOpen(false));
        app.insert_resource(GotoPalette::default());
        app.insert_resource(LiveWorld::default());
        app.insert_resource(ActiveBeacon::default());
        app.insert_resource(PlanView {
            enabled: false,
            scale: 1.0,
        });
        app.world_mut()
            .spawn((viewer_input_map(), ActionState::<ViewerAction>::default()));
        app.add_systems(
            Update,
            (
                camera_controls,
                deck_and_keymap,
                goto_palette,
                target_beacon,
            )
                .chain(),
        );
        app
    }

    fn rig(app: &mut App) -> (Vec3, f32) {
        let rig = app.world().resource::<CameraRig>();
        (rig.target, rig.yaw)
    }

    fn hold(app: &mut App, key: KeyCode) {
        for held in HELD_KEYS {
            held.release(app.world_mut());
        }
        app.update();
        key.press(app.world_mut());
        app.update();
    }

    fn tap(app: &mut App, key: KeyCode) {
        key.press(app.world_mut());
        app.update();
        key.release(app.world_mut());
        app.update();
    }

    fn type_text(app: &mut App, text: &str) {
        for ch in text.chars() {
            tap(app, key_for_char(ch));
        }
    }

    fn key_for_char(ch: char) -> KeyCode {
        match ch.to_ascii_lowercase() {
            'a' => KeyCode::KeyA,
            'b' => KeyCode::KeyB,
            'c' => KeyCode::KeyC,
            'd' => KeyCode::KeyD,
            'e' => KeyCode::KeyE,
            'f' => KeyCode::KeyF,
            'g' => KeyCode::KeyG,
            'h' => KeyCode::KeyH,
            'i' => KeyCode::KeyI,
            'j' => KeyCode::KeyJ,
            'k' => KeyCode::KeyK,
            'l' => KeyCode::KeyL,
            'm' => KeyCode::KeyM,
            'n' => KeyCode::KeyN,
            'o' => KeyCode::KeyO,
            'p' => KeyCode::KeyP,
            'q' => KeyCode::KeyQ,
            'r' => KeyCode::KeyR,
            's' => KeyCode::KeyS,
            't' => KeyCode::KeyT,
            'u' => KeyCode::KeyU,
            'v' => KeyCode::KeyV,
            'w' => KeyCode::KeyW,
            'x' => KeyCode::KeyX,
            'y' => KeyCode::KeyY,
            'z' => KeyCode::KeyZ,
            '0' => KeyCode::Digit0,
            '1' => KeyCode::Digit1,
            '2' => KeyCode::Digit2,
            '3' => KeyCode::Digit3,
            '4' => KeyCode::Digit4,
            '5' => KeyCode::Digit5,
            '6' => KeyCode::Digit6,
            '7' => KeyCode::Digit7,
            '8' => KeyCode::Digit8,
            '9' => KeyCode::Digit9,
            ' ' => KeyCode::Space,
            '-' => KeyCode::Minus,
            '\'' => KeyCode::Quote,
            other => panic!("no test key for {other}"),
        }
    }

    fn live_snapshot() -> sim::WorldSnapshot {
        sim::World::generate(1, 0).expect("layout").snapshot()
    }

    #[test]
    fn keyboard_pan_is_100_metres_per_second_and_stays_level() {
        let delta = keyboard_pan_delta(Vec2::new(1.0, -0.5), 2.0, Vec3::X, Vec3::Y, 44.0);
        assert_eq!(delta, Vec3::new(200.0, -100.0, 0.0));

        let mut app = camera_app();
        app.update();
        let (start, yaw) = rig(&mut app);
        let (_, forward) = pan_basis(app.world().resource::<CameraRig>());
        hold(&mut app, KeyCode::KeyW);
        let (end, end_yaw) = rig(&mut app);
        let moved = end - start;
        let dt = app.world().resource::<Time>().delta_secs();
        assert!(dt > 0.0);
        assert!((moved.dot(forward) - CAMERA_PAN_SPEED_M_S * dt).abs() < 1e-2);
        assert!(moved.z.abs() < 1e-4);
        assert_eq!(end.z, start.z);
        assert_eq!(end_yaw, yaw);
        assert_eq!(CAMERA_PAN_SPEED_M_S, 100.0);
    }

    #[test]
    fn a_strafes_and_q_orbits_without_changing_height() {
        let mut app = camera_app();
        app.update();
        let (start, yaw) = rig(&mut app);
        let (right, _) = pan_basis(app.world().resource::<CameraRig>());

        hold(&mut app, KeyCode::KeyA);
        let (after_a, yaw_after_a) = rig(&mut app);
        let a_move = after_a - start;
        let dt = app.world().resource::<Time>().delta_secs();
        assert!((a_move.dot(-right) - CAMERA_PAN_SPEED_M_S * dt).abs() < 1e-2);
        assert!(a_move.z.abs() < 1e-4);
        assert_eq!(yaw_after_a, yaw);

        let (before_q, _) = rig(&mut app);
        hold(&mut app, KeyCode::KeyQ);
        let (after_q, yaw_after_q) = rig(&mut app);
        assert_eq!(after_q, before_q);
        let orbit_dt = app.world().resource::<Time>().delta_secs();
        assert!((yaw_after_q - yaw + CAMERA_YAW_SPEED_RAD_S * orbit_dt).abs() < 1e-3);
    }

    #[test]
    fn other_camera_keys_keep_their_directions() {
        let mut app = camera_app();
        app.update();
        let (start, _) = rig(&mut app);
        let (right, forward) = pan_basis(app.world().resource::<CameraRig>());

        hold(&mut app, KeyCode::KeyD);
        let (after_d, _) = rig(&mut app);
        let dt = app.world().resource::<Time>().delta_secs();
        assert!(((after_d - start).dot(right) - CAMERA_PAN_SPEED_M_S * dt).abs() < 1e-2);

        hold(&mut app, KeyCode::KeyS);
        let (after_s, _) = rig(&mut app);
        let dt = app.world().resource::<Time>().delta_secs();
        assert!(((after_s - after_d).dot(-forward) - CAMERA_PAN_SPEED_M_S * dt).abs() < 1e-2);

        let (_, yaw_before_e) = rig(&mut app);
        hold(&mut app, KeyCode::KeyE);
        let (_, yaw_after_e) = rig(&mut app);
        let dt = app.world().resource::<Time>().delta_secs();
        assert!((yaw_after_e - yaw_before_e - CAMERA_YAW_SPEED_RAD_S * dt).abs() < 1e-3);

        let (before_pitch, _) = rig(&mut app);
        let pitch_before_r = app.world().resource::<CameraRig>().pitch;
        hold(&mut app, KeyCode::KeyR);
        let (after_r, _) = rig(&mut app);
        let pitch_after_r = app.world().resource::<CameraRig>().pitch;
        let dt = app.world().resource::<Time>().delta_secs();
        assert_eq!(after_r, before_pitch);
        assert!((pitch_after_r - pitch_before_r - CAMERA_PITCH_SPEED_RAD_S * dt).abs() < 1e-3);
        assert!(pitch_after_r < CAM_PITCH_MAX);

        hold(&mut app, KeyCode::KeyF);
        let (after_f, _) = rig(&mut app);
        let pitch_after_f = app.world().resource::<CameraRig>().pitch;
        let dt = app.world().resource::<Time>().delta_secs();
        assert_eq!(after_f, before_pitch);
        assert!((pitch_after_r - pitch_after_f - CAMERA_PITCH_SPEED_RAD_S * dt).abs() < 1e-3);
        assert!(pitch_after_f > CAM_PITCH_MIN);

        let (before_c, _) = rig(&mut app);
        let pitch_before_c = app.world().resource::<CameraRig>().pitch;
        hold(&mut app, KeyCode::KeyC);
        let (after_c, _) = rig(&mut app);
        let dt = app.world().resource::<Time>().delta_secs();
        assert!((after_c.z - before_c.z - CAMERA_VERTICAL_SPEED_M_S * dt).abs() < 1e-2);
        assert_eq!(after_c.x, before_c.x);
        assert_eq!(after_c.y, before_c.y);
        assert_eq!(app.world().resource::<CameraRig>().pitch, pitch_before_c);

        hold(&mut app, KeyCode::KeyV);
        let (after_v, _) = rig(&mut app);
        let dt = app.world().resource::<Time>().delta_secs();
        assert!((after_c.z - after_v.z - CAMERA_VERTICAL_SPEED_M_S * dt).abs() < 1e-2);
        assert_eq!(after_v.x, before_c.x);
        assert_eq!(after_v.y, before_c.y);
    }

    #[test]
    fn t_places_a_beacon_at_the_target_for_two_seconds() {
        let mut app = camera_app();
        app.update();
        let (target, yaw) = rig(&mut app);
        let pitch = app.world().resource::<CameraRig>().pitch;
        let distance = app.world().resource::<CameraRig>().distance;
        assert_eq!(beacon_at(&mut app), None);

        hold(&mut app, KeyCode::KeyT);
        assert_eq!(rig(&mut app).0, target);
        assert_eq!(rig(&mut app).1, yaw);
        assert_eq!(app.world().resource::<CameraRig>().pitch, pitch);
        assert_eq!(app.world().resource::<CameraRig>().distance, distance);
        assert_eq!(beacon_at(&mut app), Some(target));
        assert!(
            (app.world().resource::<ActiveBeacon>().remaining - TARGET_BEACON_SECONDS).abs() < 1e-4
        );

        // Virtual time clamps a 1s manual step to 250ms unless this is raised.
        app.world_mut()
            .resource_mut::<Time<Virtual>>()
            .set_max_delta(Duration::from_secs(4));

        app.update();
        let dt = app.world().resource::<Time>().delta_secs();
        assert!((dt - 1.0).abs() < 1e-3);
        assert!((app.world().resource::<ActiveBeacon>().remaining - 1.0).abs() < 1e-3);
        assert_eq!(beacon_at(&mut app), Some(target));
        assert_eq!(rig(&mut app).0, target);

        app.update();
        let dt = app.world().resource::<Time>().delta_secs();
        assert!((dt - 1.0).abs() < 1e-3);
        assert!(app.world().resource::<ActiveBeacon>().remaining <= 0.0);
        assert_eq!(beacon_at(&mut app), None);
        assert_eq!(rig(&mut app).0, target);
        assert_eq!(rig(&mut app).1, yaw);
        assert_eq!(app.world().resource::<CameraRig>().pitch, pitch);
        assert_eq!(app.world().resource::<CameraRig>().distance, distance);
    }

    #[test]
    fn page_up_and_page_down_change_deck_without_moving_the_camera() {
        let mut app = camera_app();
        app.update();
        let (start, yaw) = rig(&mut app);
        let eye_z = rig_transform(app.world().resource::<CameraRig>())
            .translation
            .z;

        hold(&mut app, KeyCode::PageUp);
        assert_eq!(app.world().resource::<CurrentDeck>().0, 7);
        let (after_up, yaw_after_up) = rig(&mut app);
        assert_eq!(after_up, start);
        assert_eq!(yaw_after_up, yaw);
        assert_eq!(
            rig_transform(app.world().resource::<CameraRig>())
                .translation
                .z,
            eye_z
        );

        app.world_mut().resource_mut::<CurrentDeck>().0 = DECK_COUNT - 1;
        hold(&mut app, KeyCode::PageUp);
        assert_eq!(app.world().resource::<CurrentDeck>().0, DECK_COUNT - 1);
        assert_eq!(rig(&mut app).0, start);

        app.world_mut().resource_mut::<CurrentDeck>().0 = 0;
        hold(&mut app, KeyCode::PageDown);
        assert_eq!(app.world().resource::<CurrentDeck>().0, 0);
        assert_eq!(rig(&mut app).0, start);

        app.world_mut().resource_mut::<CurrentDeck>().0 = 7;
        hold(&mut app, KeyCode::PageDown);
        assert_eq!(app.world().resource::<CurrentDeck>().0, 6);
        assert_eq!(rig(&mut app).0, start);
        assert_eq!(
            rig_transform(app.world().resource::<CameraRig>())
                .translation
                .z,
            eye_z
        );
    }

    #[test]
    fn perspective_far_keeps_the_sea_inside_a_full_dolly() {
        let grid = sea_rest_grid();
        let center_x = SHIP_LENGTH_M * 0.5;
        let center_y = SHIP_BEAM_M * 0.5;
        let radius = grid.positions.iter().fold(0.0_f32, |best, point| {
            let dx = point[0] - center_x;
            let dy = point[1] - center_y;
            best.max((dx * dx + dy * dy).sqrt())
        });
        assert!(PERSPECTIVE_FAR_M > CAM_MAX_DISTANCE_M + radius);
        assert!(PERSPECTIVE_FAR_M > sim::ISLAND_DISTANCE_M as f32 + sim::ISLAND_SIDE_M as f32);
    }

    #[test]
    fn plan_camera_height_does_not_follow_the_deck() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(CameraRig::default_for_deck(6));
        app.insert_resource(CurrentDeck(0));
        app.insert_resource(PlanView {
            enabled: true,
            scale: 1.0,
        });
        app.world_mut().spawn((
            GameCamera3d,
            Transform::default(),
            Projection::Perspective(PerspectiveProjection::default()),
        ));
        app.add_systems(Update, apply_camera);

        app.update();
        let mut query = app.world_mut().query::<&Transform>();
        let low = query.single(app.world()).unwrap().translation.z;

        app.world_mut().resource_mut::<CurrentDeck>().0 = DECK_COUNT - 1;
        app.update();
        let mut query = app.world_mut().query::<&Transform>();
        let high = query.single(app.world()).unwrap().translation.z;

        assert_eq!(low, plan_camera_z());
        assert_eq!(high, low);
        assert!(plan_camera_z() > (DECK_COUNT - 1) as f32 * DECK_HEIGHT_M);
    }

    #[test]
    fn keymap_names_the_swapped_keys() {
        let pan = BINDINGS
            .iter()
            .find(|binding| binding.action == "Pan")
            .unwrap();
        let orbit = BINDINGS
            .iter()
            .find(|binding| binding.action == "Orbit")
            .unwrap();
        assert_eq!(pan.keys, "W A S D");
        assert_eq!(orbit.keys, "Q / E, or right-drag");
        let pitch = BINDINGS
            .iter()
            .find(|binding| binding.action == "Pitch")
            .unwrap();
        let lift = BINDINGS
            .iter()
            .find(|binding| binding.action == "Lift")
            .unwrap();
        let beacon = BINDINGS
            .iter()
            .find(|binding| binding.action == "Beacon")
            .unwrap();
        assert_eq!(pitch.keys, "R / F");
        assert_eq!(lift.keys, "C / V");
        assert_eq!(beacon.keys, "T");
        let help = BINDINGS
            .iter()
            .find(|binding| binding.action == "Help")
            .unwrap();
        let goto = BINDINGS
            .iter()
            .find(|binding| binding.action == "Goto")
            .unwrap();
        assert_eq!(help.keys, "H");
        assert_eq!(goto.keys, "G");
        assert_eq!(
            format!("{:?}", pan_binding()),
            format!(
                "{:?}",
                viewer_input_map()
                    .get_dual_axislike(&ViewerAction::Pan)
                    .unwrap()[0]
            )
        );
        assert_eq!(
            format!("{:?}", orbit_binding()),
            format!(
                "{:?}",
                viewer_input_map()
                    .get_axislike(&ViewerAction::OrbitYaw)
                    .unwrap()[0]
            )
        );
    }

    #[test]
    fn h_opens_the_help_page_and_g_opens_goto() {
        let mut app = camera_app();
        app.update();
        assert!(!app.world().resource::<KeymapOpen>().0);
        assert!(!app.world().resource::<GotoPalette>().open);

        tap(&mut app, KeyCode::KeyH);
        assert!(app.world().resource::<KeymapOpen>().0);
        tap(&mut app, KeyCode::KeyH);
        assert!(!app.world().resource::<KeymapOpen>().0);

        tap(&mut app, KeyCode::KeyG);
        assert!(app.world().resource::<GotoPalette>().open);
        tap(&mut app, KeyCode::Escape);
        assert!(!app.world().resource::<GotoPalette>().open);
    }

    #[test]
    fn enter_moves_the_camera_target_to_a_suggested_location() {
        let mut app = camera_app();
        let snapshot = live_snapshot();
        let bridge = snapshot
            .rooms
            .iter()
            .find(|room| room.name == "Bridge" && room.deck == 12)
            .expect("bridge");
        let (x, y) = sim::polygon_centroid(&bridge.polygon);
        let expected = Vec3::new(x, y, (12.0 + 0.45) * DECK_HEIGHT_M);
        app.world_mut().resource_mut::<LiveWorld>().snapshot = Some(snapshot);
        app.update();
        let (start, _) = rig(&mut app);
        assert_ne!(start, expected);

        tap(&mut app, KeyCode::KeyG);
        type_text(&mut app, "bridge");
        let palette = app.world().resource::<GotoPalette>();
        assert!(palette.open);
        assert_eq!(palette.query, "bridge");
        let suggestions = palette.suggestions();
        assert_eq!(suggestions[0].label, "Bridge - Deck 12 Bridge");
        assert_eq!(suggestions[0].target, expected);

        tap(&mut app, KeyCode::Enter);
        assert!(!app.world().resource::<GotoPalette>().open);
        assert_eq!(rig(&mut app).0, expected);
        assert_eq!(app.world().resource::<CurrentDeck>().0, 12);
    }

    #[test]
    fn goto_island_then_a_deck_restores_the_ship_camera() {
        let mut app = camera_app();
        app.world_mut().resource_mut::<LiveWorld>().snapshot = Some(live_snapshot());
        app.update();

        tap(&mut app, KeyCode::KeyG);
        type_text(&mut app, "Island");
        tap(&mut app, KeyCode::Enter);
        {
            let rig = app.world().resource::<CameraRig>();
            assert!((rig.distance - CAM_ISLAND_DISTANCE_M).abs() < 1e-3);
            assert!((rig.pitch - CAM_ISLAND_PITCH).abs() < 1e-3);
        }

        tap(&mut app, KeyCode::KeyG);
        type_text(&mut app, "bridge");
        tap(&mut app, KeyCode::Enter);
        let ship = CameraRig::default_for_deck(12);
        let rig = app.world().resource::<CameraRig>();
        assert_eq!(app.world().resource::<CurrentDeck>().0, 12);
        assert!((rig.distance - ship.distance).abs() < 1e-3);
        assert!((rig.pitch - ship.pitch).abs() < 1e-3);
        assert!((rig.yaw - ship.yaw).abs() < 1e-3);
    }

    #[test]
    fn ship_goto_keeps_the_orbit_when_the_camera_never_left_the_ship() {
        let mut app = camera_app();
        app.world_mut().resource_mut::<LiveWorld>().snapshot = Some(live_snapshot());
        app.update();
        {
            let mut rig = app.world_mut().resource_mut::<CameraRig>();
            rig.distance = 80.0;
            rig.pitch = 0.40;
            rig.yaw = 1.10;
        }

        tap(&mut app, KeyCode::KeyG);
        type_text(&mut app, "bridge");
        tap(&mut app, KeyCode::Enter);
        let rig = app.world().resource::<CameraRig>();
        assert_eq!(app.world().resource::<CurrentDeck>().0, 12);
        assert!((rig.distance - 80.0).abs() < 1e-3);
        assert!((rig.pitch - 0.40).abs() < 1e-3);
        assert!((rig.yaw - 1.10).abs() < 1e-3);
        assert!(!rig.island_framing);
    }

    #[test]
    fn plan_view_stays_on_the_ship_after_an_island_goto() {
        let mut app = camera_app();
        app.world_mut().resource_mut::<LiveWorld>().snapshot = Some(live_snapshot());
        app.update();
        let start = app.world().resource::<CameraRig>().target;

        tap(&mut app, KeyCode::KeyP);
        assert!(app.world().resource::<PlanView>().enabled);
        tap(&mut app, KeyCode::KeyG);
        type_text(&mut app, "Island");
        tap(&mut app, KeyCode::Enter);
        let rig = app.world().resource::<CameraRig>();
        assert!((rig.target - start).length() < 1e-3);
        assert!(!rig.island_framing);
        assert!((rig.distance - CAM_DEFAULT_DISTANCE_M).abs() < 1e-3);
    }

    #[test]
    fn plan_pan_uses_the_ship_camera_distance() {
        let island = keyboard_pan_delta(Vec2::X, 1.0, Vec3::X, Vec3::Y, CAM_ISLAND_DISTANCE_M);
        let plan = keyboard_pan_delta(Vec2::X, 1.0, Vec3::X, Vec3::Y, CAM_DEFAULT_DISTANCE_M);
        assert!((island.x - CAMERA_FAR_PAN_SPEED_M_S).abs() < 1e-3);
        assert!((plan.x - CAMERA_PAN_SPEED_M_S).abs() < 1e-3);
    }

    #[test]
    fn goto_picks_up_rooms_when_the_snapshot_arrives() {
        let mut app = camera_app();
        app.update();
        tap(&mut app, KeyCode::KeyG);
        type_text(&mut app, "bridge");
        assert!(!app
            .world()
            .resource::<GotoPalette>()
            .suggestions()
            .iter()
            .any(|location| location.label.starts_with("Bridge - ")));

        app.world_mut().resource_mut::<LiveWorld>().snapshot = Some(live_snapshot());
        app.update();
        assert!(app
            .world()
            .resource::<GotoPalette>()
            .suggestions()
            .iter()
            .any(|location| location.label == "Bridge - Deck 12 Bridge"));
    }

    #[test]
    fn enter_keeps_the_highlighted_suggestion_when_it_reports_text() {
        let mut app = camera_app();
        app.world_mut().resource_mut::<LiveWorld>().snapshot = Some(live_snapshot());
        app.update();
        tap(&mut app, KeyCode::KeyG);
        type_text(&mut app, "bridge");
        tap(&mut app, KeyCode::ArrowDown);
        let chosen = app
            .world()
            .resource::<GotoPalette>()
            .chosen()
            .expect("second suggestion");
        assert_eq!(app.world().resource::<GotoPalette>().selected, 1);

        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Enter,
            logical_key: Key::Enter,
            state: ButtonState::Pressed,
            text: Some("\r".into()),
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert!(!app.world().resource::<GotoPalette>().open);
        assert_eq!(rig(&mut app).0, chosen.target);
        assert_eq!(app.world().resource::<CurrentDeck>().0, chosen.deck);
    }

    #[test]
    fn directional_light_sun_shades_decks_and_bulkheads() {
        let rotation = sun_light_rotation();
        let to_sun = to_sun_direction(rotation);
        assert_eq!(to_sun, Transform::from_rotation(rotation).back().as_vec3());
        assert!(
            to_sun.z > 0.45,
            "deck tops should receive direct sun, got {to_sun:?}"
        );
        assert!(
            to_sun.xy().length() > 0.65,
            "port and starboard bulkheads should shade differently, got {to_sun:?}"
        );
        let packed = sun_uniform(rotation, 1.0);
        assert_eq!(packed.truncate(), to_sun);
        assert!((packed.w - super::SUN_DIFFUSE_GAIN).abs() < 1e-6);
        let night = sun_uniform(rotation, 0.0);
        assert!(night.w.abs() < 1e-6);
    }

    #[test]
    fn florida_night_lights_the_ship_from_above() {
        let night = sim::unix_at_florida_minute(2026, 12, 26, 23 * 60).expect("23:00");
        assert!(sim::florida_sun_elevation_deg(night) < 0.0);
        let to_sun = to_sun_direction(live_sun_rotation(night));
        assert!(
            to_sun.z > 0.45,
            "night light should come from the sky, got {to_sun:?}"
        );
        assert!(florida_daylight(night).abs() < 1e-6);
    }

    #[test]
    fn balcony_glass_starts_on_the_current_florida_sky() {
        let night = crate::balcony_glass::glass_material(0.0);
        let noon = crate::balcony_glass::glass_material(1.0);
        assert_ne!(night.horizon, noon.horizon);
        assert_ne!(night.zenith, noon.zenith);
    }

    #[test]
    fn open_deck_shows_its_rooms_and_only_the_outside_below() {
        assert!(part_visible(DeckLayer::Interior, 4, 4));
        assert!(!part_visible(DeckLayer::Interior, 3, 4));
        assert!(!part_visible(DeckLayer::Interior, 5, 4));
        assert!(part_visible(DeckLayer::Shell, 0, 4));
        assert!(part_visible(DeckLayer::Shell, 4, 4));
        assert!(part_visible(DeckLayer::Lid, 3, 4));
        assert!(!part_visible(DeckLayer::Lid, 4, 4));
        assert!(!part_visible(DeckLayer::Lid, 5, 4));
        assert!(!part_visible(DeckLayer::Lid, 0, 0));
    }

    #[test]
    fn lower_deck_lid_stays_under_the_next_floor_and_inside_the_wall() {
        let floor_top = 3.0 * DECK_HEIGHT_M + FLOOR_THICKNESS_M;
        let center = lid_center_z(floor_top);
        let lid_top = center + HULL_PLATE_HALF_THICKNESS_M;
        let next_floor = 4.0 * DECK_HEIGHT_M;
        assert!(lid_top < next_floor);
        assert!(lid_top < floor_top + SHELL_TOP_M);
        assert!(center > floor_top);
    }

    #[test]
    fn clip_material_stays_opaque_and_shaders_discard_above_the_cut() {
        assert_eq!(CLIP_ALPHA_MODE, AlphaMode::Opaque);
        let forward = include_str!("shaders/ship_clip_forward.wgsl");
        let prepass = include_str!("shaders/ship_clip_prepass.wgsl");
        assert!(
            forward.contains("discard"),
            "forward clip shader must discard fragments above the cut"
        );
        assert!(
            prepass.contains("discard"),
            "prepass clip shader must discard fragments above the cut"
        );
        assert!(
            !forward.contains("material.clip_data.y"),
            "forward clip shader must not fade the cut with alpha"
        );
    }

    #[test]
    fn idle_crew_stand_with_local_y_toward_world_z() {
        let idle = crew_stand_transform(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        assert!(idle.up().z > 0.99);
        let walking = crew_stand_transform(Vec3::ZERO, Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0));
        assert!(walking.up().z > 0.99);
    }

    #[test]
    fn changing_decks_hides_lower_rooms_and_closes_them() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(CurrentDeck(1));
        app.add_systems(Update, sync_deck_layers);
        let shell = app
            .world_mut()
            .spawn((
                DeckPart {
                    deck: 0,
                    layer: DeckLayer::Shell,
                },
                Visibility::Hidden,
            ))
            .id();
        let below = app
            .world_mut()
            .spawn((
                DeckPart {
                    deck: 0,
                    layer: DeckLayer::Interior,
                },
                Visibility::Inherited,
            ))
            .id();
        let lid = app
            .world_mut()
            .spawn((
                DeckPart {
                    deck: 0,
                    layer: DeckLayer::Lid,
                },
                Visibility::Hidden,
            ))
            .id();
        let open_rooms = app
            .world_mut()
            .spawn((
                DeckPart {
                    deck: 1,
                    layer: DeckLayer::Interior,
                },
                Visibility::Hidden,
            ))
            .id();
        let open_lid = app
            .world_mut()
            .spawn((
                DeckPart {
                    deck: 1,
                    layer: DeckLayer::Lid,
                },
                Visibility::Inherited,
            ))
            .id();

        app.update();
        assert_eq!(layer_visibility(&app, shell), Visibility::Inherited);
        assert_eq!(layer_visibility(&app, below), Visibility::Hidden);
        assert_eq!(layer_visibility(&app, lid), Visibility::Inherited);
        assert_eq!(layer_visibility(&app, open_rooms), Visibility::Inherited);
        assert_eq!(layer_visibility(&app, open_lid), Visibility::Hidden);

        app.world_mut().resource_mut::<CurrentDeck>().0 = 0;
        app.update();
        assert_eq!(layer_visibility(&app, shell), Visibility::Inherited);
        assert_eq!(layer_visibility(&app, below), Visibility::Inherited);
        assert_eq!(layer_visibility(&app, lid), Visibility::Hidden);
        assert_eq!(layer_visibility(&app, open_rooms), Visibility::Hidden);
        assert_eq!(layer_visibility(&app, open_lid), Visibility::Hidden);
    }

    fn beacon_at(app: &mut App) -> Option<Vec3> {
        let mut query = app
            .world_mut()
            .query_filtered::<(&Transform, &PointLight), With<TargetBeacon>>();
        let mut found = None;
        for (transform, light) in query.iter(app.world()) {
            let color = light.color.to_linear();
            assert!(color.red > color.green && color.red > color.blue);
            assert!(found.is_none());
            found = Some(transform.translation);
        }
        found
    }

    fn layer_visibility(app: &App, entity: Entity) -> Visibility {
        *app.world()
            .get_entity(entity)
            .unwrap()
            .get::<Visibility>()
            .unwrap()
    }
}
