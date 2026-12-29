//! Server-authoritative ship simulation.
//!
//! The world is a deck of rooms in metres, not a 1 m cell lattice. Time advances
//! one sim second per real second. Callers persist [`World`] and only the server
//! should call [`World::step`].

mod command;
mod cores;
mod economy;
mod fittings;
mod florida;
mod geom;
mod hull;
mod island;
mod kinds;
mod layout;
mod processes;
mod proto;
mod recipes;
mod support;
mod world;
mod zones;

pub use command::{authorize, Command, Role, ViewOnly};
pub use cores::{escalator_deck, Footprint, ESCALATOR, FWD_LAST_DECK};
pub use economy::{
    catalog_mj_from_usd, catalog_priced, days_until_tender, hotel_quality, is_tender_arrival,
    lng_usd_per_kg, unit_price_usd, weekly_tender_order, HotelEconomy, TenderLine,
    FOOD_SUPPLEMENT_FRACTION, OPENING_CASH_USD, TENDER_MINUTE, USD_PER_MJ, WEEKLY_METAL_KG,
    WEEKLY_TIMBER_KG,
};
pub use fittings::{cabin_fittings, contents_label, fitting_inside_room, Fitting, FittingKind};
pub use florida::{
    florida_civil_day, florida_daylight, florida_minute_of_day, florida_offset_seconds,
    florida_sun_azimuth_deg, florida_sun_elevation_deg, florida_week_monday,
    florida_weekday_monday0, format_unix_florida, is_florida_night, is_night_minute,
    unix_at_florida_minute, CREW_COUNT, NIGHT_END_MIN, NIGHT_START_MIN, POPULATION,
    SLEEPERS_PER_BERTH,
};
pub use geom::{polygon_area, polygon_centroid, segment_crosses_span, shared_edge_span, EdgeSpan};
pub use hull::{
    beam_for_deck, deck_hull, deck_hull_polygon, deck_hull_polygon_upper, hull_for_deck,
    point_in_polygon, point_on_deck, rect_on_deck, DeckHull, DECKHOUSE_BEAM_M, DRAFT_M,
    GANGWAY_DECK, GANGWAY_X0, GANGWAY_X1, INNER_BOTTOM_M, MACHINERY_FLOOR_M, PARK_X0, PARK_X1,
    PARK_Y0, PARK_Y1, PEARL_DIAMETER_M, PEARL_X, PEARL_Y, SHIP_BEAM_M, SHIP_LENGTH_M,
    UPPER_DECK_START, WATERLINE_BEAM_M,
};
pub use island::{
    island_center, island_distance_m, island_origin, ship_center, Island, IslandStores, IslandView,
    WarehouseStocks, COMBINED_POPULATION, ISLAND_DISTANCE_M, ISLAND_POPULATION, ISLAND_SIDE_M,
    SUPPLY_PERIOD_DAYS, WAREHOUSE_HORIZON_DAYS,
};
pub use kinds::{Activity, Department, Good, PowerClass, RoomKind, Skill, HOUSEHOLD_CONSUMABLES};
#[cfg(not(test))]
pub use layout::lifeboat_bays;
pub use layout::{LifeboatBay, DECK_COUNT, DECK_HEIGHT_M, DECK_NAMES};
pub use processes::{
    catalog_mj, scarcity_index, scarcity_mj, CABIN_SETPOINT_C, KWH_TO_MJ, LNG_BOILOFF_PER_DAY,
    STATION_KEEPING_KW, WASTEWATER_HOLD_L, WATER_STORE_CAP_L,
};
pub use proto::{
    format_unix_utc, respond_to_client, ClientMessage, CommunityTotals, CrewView, RoomView,
    ServerMessage, StockView, WorldDelta, WorldSnapshot,
};
pub use recipes::{recipe, Recipe, RecipeId, ENVIRONMENTAL_SINK, ENVIRONMENTAL_SOURCE};
pub use support::{CropStress, EngineSet, SupportPlant, HYDRO_CYCLE_DAYS, LNG_ENDOWMENT_KG};
pub use world::{
    allocate_power, on_shift, CrewMember, Crop, Deck, Door, DoorClass, Job, MemoryStore,
    PowerReport, Room, Station, Stock, World, STEP_SECONDS, WALK_METRES_PER_SECOND,
};
pub use zones::{
    on_zone_cut, zone_of, zones, Zone, BULKHEAD_DECK, LONGITUDINAL_CUT_M, TRANSVERSE_CUTS_M,
};

#[cfg(test)]
#[test]
fn three_beams() {
    assert_eq!(WATERLINE_BEAM_M, 48.5);
    assert_eq!(DECKHOUSE_BEAM_M, 57.8);
    assert_eq!(SHIP_BEAM_M, 65.8);
    assert_eq!(beam_for_deck(0), WATERLINE_BEAM_M);
    assert_eq!(beam_for_deck(1), WATERLINE_BEAM_M);
    assert_eq!(beam_for_deck(12), SHIP_BEAM_M);
    let upper = deck_hull_polygon_upper();
    let upper_width = upper.iter().map(|point| point.y).fold(f32::MIN, f32::max)
        - upper.iter().map(|point| point.y).fold(f32::MAX, f32::min);
    assert!(
        (upper_width - DECKHOUSE_BEAM_M).abs() < 0.05,
        "cabin outline is {upper_width} m wide"
    );
    for deck in 2..DECK_COUNT {
        if deck == 12 {
            continue;
        }
        assert_eq!(beam_for_deck(deck), DECKHOUSE_BEAM_M);
    }
    for deck in 0..DECK_COUNT {
        for outline in &deck_hull(deck).outlines {
            let min_y = outline.iter().map(|point| point.y).fold(f32::MAX, f32::min);
            let max_y = outline.iter().map(|point| point.y).fold(f32::MIN, f32::max);
            let width = max_y - min_y;
            assert!(
                width <= beam_for_deck(deck) + 0.05,
                "deck {deck} outline is {width} m wide"
            );
        }
    }
    let built = layout::build_ship().expect("rooms inside the hull");
    for room in &built.rooms {
        for point in &room.polygon {
            assert!(
                point_on_deck(room.deck as usize, glam::Vec2::new(point[0], point[1])),
                "{} on deck {} is outside the hull",
                room.name,
                room.deck
            );
        }
    }
}

#[cfg(test)]
#[test]
fn draft_and_inner_bottom() {
    assert_eq!(DRAFT_M, 9.25);
    const {
        assert!(INNER_BOTTOM_M > 0.0);
        assert!(INNER_BOTTOM_M < MACHINERY_FLOOR_M);
    };
    assert!((INNER_BOTTOM_M - 2.0).abs() < 1e-4);
    assert_eq!(DECK_COUNT, 20);
    assert_eq!(DECK_HEIGHT_M, 3.0);
    assert_eq!(DECK_NAMES[0], "Machinery");
    assert_eq!(DECK_NAMES.len(), 20);
}

#[cfg(test)]
#[test]
fn balcony_berth_area() {
    use crate::geom::polygon_area;
    use crate::kinds::RoomKind;

    let built = layout::build_ship().expect("layout");
    let berths = built
        .rooms
        .iter()
        .filter(|room| room.kind == RoomKind::Berth)
        .count();
    println!("berth count {berths}");
    let area = |room: &Room| polygon_area(&room.polygon);
    let near = |got: f32, want: f32| (got - want).abs() <= 0.5;
    let cabins: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.name == "Cabin")
        .collect();
    let balconies: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.name == "Balcony")
        .collect();
    let park: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.name == "Park cabin")
        .collect();
    assert!(!cabins.is_empty());
    assert!(!balconies.is_empty());
    assert!(!park.is_empty());
    assert!(cabins.iter().all(|room| near(area(room), 18.9)));
    assert!(balconies.iter().all(|room| near(area(room), 4.6)));
    assert!(park.iter().all(|room| near(area(room), 17.4)));
    for deck in [5_u8, 6, 18] {
        assert_eq!(
            built
                .rooms
                .iter()
                .filter(|room| room.deck == deck && room.kind == RoomKind::Berth)
                .count(),
            0,
            "deck {deck} has a berth"
        );
    }
    for deck in [15_u8, 16, 17] {
        assert!(
            built
                .rooms
                .iter()
                .any(|room| room.deck == deck && room.name == "Suite"),
            "deck {deck} has no suite"
        );
    }
    let room = |id: u32| built.rooms.iter().find(|room| room.id == id);
    for door in &built.doors {
        let (Some(from), Some(to)) = (room(door.from_room), room(door.to_room)) else {
            continue;
        };
        let into_atrium = |name: &str| name.contains("atrium");
        assert!(
            !(from.kind == RoomKind::Berth && into_atrium(&to.name)
                || to.kind == RoomKind::Berth && into_atrium(&from.name)),
            "{} on deck {} doors into {}",
            from.name,
            from.deck,
            to.name
        );
    }
}

#[cfg(test)]
#[test]
fn zone_limits() {
    use crate::kinds::RoomKind;

    let cells = zones();
    assert!(!cells.is_empty());
    for cell in &cells {
        let length = cell.x1 - cell.x0;
        let width = cell.y1 - cell.y0;
        assert!(length <= 48.0, "zone length {length}");
        assert!(width <= 48.0, "zone width {width}");
        assert!(length * width <= 1600.0, "zone area {}", length * width);
    }
    let below: Vec<_> = (0..BULKHEAD_DECK).map(|_| TRANSVERSE_CUTS_M).collect();
    assert!(below.windows(2).all(|pair| pair[0] == pair[1]));
    assert_eq!(TRANSVERSE_CUTS_M, below[0]);

    let built = layout::build_ship().expect("layout");
    for room in built
        .rooms
        .iter()
        .filter(|room| room.kind == RoomKind::Berth)
    {
        let min_x = room
            .polygon
            .iter()
            .map(|point| point[0])
            .fold(f32::MAX, f32::min);
        let max_x = room
            .polygon
            .iter()
            .map(|point| point[0])
            .fold(f32::MIN, f32::max);
        let min_y = room
            .polygon
            .iter()
            .map(|point| point[1])
            .fold(f32::MAX, f32::min);
        let max_y = room
            .polygon
            .iter()
            .map(|point| point[1])
            .fold(f32::MIN, f32::max);
        for cut in TRANSVERSE_CUTS_M {
            assert!(
                !(min_x < cut && max_x > cut),
                "{} on deck {} crosses x {cut}",
                room.name,
                room.deck
            );
        }
        assert!(
            !(min_y < LONGITUDINAL_CUT_M && max_y > LONGITUDINAL_CUT_M),
            "{} on deck {} crosses the spine cut",
            room.name,
            room.deck
        );
    }
    assert!(built.doors.iter().any(|door| door.class == DoorClass::A60));
    let cabin = built
        .rooms
        .iter()
        .find(|room| room.name == "Cabin")
        .expect("cabin");
    let alley = built.doors.iter().any(|door| {
        let other = if door.from_room == cabin.id {
            door.to_room
        } else if door.to_room == cabin.id {
            door.from_room
        } else {
            return false;
        };
        door.class == DoorClass::B && built.rooms[other as usize].name.contains("alley")
    });
    assert!(alley, "a cabin door off the cut stays class B");
}

#[cfg(test)]
#[test]
fn cores_stack() {
    use crate::kinds::RoomKind;

    let built = layout::build_ship().expect("layout");
    let same_plan = |name: &str| {
        let shafts: Vec<_> = built
            .rooms
            .iter()
            .filter(|room| room.name == name)
            .collect();
        assert!(!shafts.is_empty(), "{name} missing");
        let plan = &shafts[0].polygon;
        assert!(
            shafts.iter().all(|room| room.polygon == *plan),
            "{name} moves between decks"
        );
    };
    same_plan("Aft stair");
    same_plan("Forward stair");
    same_plan("Aft elevator");
    same_plan("Forward elevator");
    assert!(built
        .rooms
        .iter()
        .any(|room| room.name == "Aft stair" && room.deck == 19));
    assert!(!built
        .rooms
        .iter()
        .any(|room| room.name == "Forward stair" && room.deck >= 19));
    let escape: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.kind == RoomKind::Stair)
        .collect();
    assert!(escape
        .iter()
        .all(|room| room.name == "Aft stair" || room.name == "Forward stair"));
    assert!(built.rooms.iter().any(|room| {
        room.name == "Aft elevator" && room.kind != RoomKind::Stair && room.deck == 5
    }));
    let mut escalators: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.name == "Escalator")
        .map(|room| room.deck)
        .collect();
    escalators.sort_unstable();
    assert_eq!(escalators, vec![2, 4, 5]);
    assert!(built
        .rooms
        .iter()
        .filter(|room| room.name == "Escalator")
        .all(|room| room.kind != RoomKind::Stair));
}

#[cfg(test)]
#[test]
fn machinery_block() {
    let built = layout::build_ship().expect("layout");
    let span = |room: &Room| {
        let min_x = room
            .polygon
            .iter()
            .map(|point| point[0])
            .fold(f32::MAX, f32::min);
        let max_x = room
            .polygon
            .iter()
            .map(|point| point[0])
            .fold(f32::MIN, f32::max);
        (min_x, max_x)
    };
    let engines: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.name == "Engine")
        .collect();
    assert_eq!(engines.len(), 6);
    assert!(engines.iter().all(|room| {
        let (x0, x1) = span(room);
        room.deck == 0 && x0 >= 90.0 && x1 <= 160.0
    }));
    let tanks: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.deck == 0 && room.name == "LNG tank")
        .collect();
    assert_eq!(tanks.len(), 2);
    assert!(tanks.iter().all(|room| {
        let (x0, x1) = span(room);
        (x1 - x0 - 27.0).abs() < 0.5
            && built
                .rooms
                .iter()
                .any(|other| other.deck == 1 && other.name == "LNG tank" && span(other) == (x0, x1))
    }));
    assert_eq!(
        built
            .rooms
            .iter()
            .filter(|room| room.name == "Pod" && room.deck == 0)
            .count(),
        3
    );
    let thrusters: Vec<_> = built
        .rooms
        .iter()
        .filter(|room| room.name == "Thruster")
        .collect();
    assert_eq!(thrusters.len(), 5);
    assert!(thrusters.iter().all(|room| {
        let (x0, _) = span(room);
        room.deck == 0 && x0 > 160.0
    }));
    assert!(built
        .rooms
        .iter()
        .any(|room| room.deck == 0 && room.name == "Switchgear"));
    assert!(built
        .rooms
        .iter()
        .any(|room| room.deck == 1 && room.name == "Wastewater and incinerator"));
    let gas_cut = TRANSVERSE_CUTS_M
        .into_iter()
        .find(|cut| *cut > 111.0)
        .unwrap_or(113.3405);
    assert!(built.rooms.iter().any(|room| {
        room.deck == 0
            && room.name == "Gas plant space"
            && span(room).0 >= gas_cut - 0.05
            && span(room).1 > gas_cut
    }));
    assert_eq!(world::SOLAR_KW, 90.0);
    let shell = (SHIP_BEAM_M - WATERLINE_BEAM_M) * 0.5;
    assert!(
        !point_on_deck(0, glam::Vec2::new(56.0, shell + 1.0)),
        "shore recess should break the shell"
    );
    assert!(point_on_deck(0, glam::Vec2::new(40.0, shell + 1.0)));
}

#[cfg(test)]
#[test]
fn lifeboat_bays() {
    let bays = layout::lifeboat_bays();
    assert_eq!(bays.len(), 17);
    let shell = (SHIP_BEAM_M - DECKHOUSE_BEAM_M) * 0.5;
    assert!(bays.iter().all(|bay| {
        bay.deck == 6
            && ((bay.y - shell).abs() < 0.05 || (bay.y - (shell + DECKHOUSE_BEAM_M)).abs() < 0.05)
    }));
    let opening = (GANGWAY_X0 + GANGWAY_X1) * 0.5;
    let deckhouse = (SHIP_BEAM_M - DECKHOUSE_BEAM_M) * 0.5;
    assert_eq!(GANGWAY_DECK, 2);
    assert!(!point_on_deck(
        GANGWAY_DECK,
        glam::Vec2::new(opening, deckhouse + 0.4)
    ));
    assert!(point_on_deck(
        GANGWAY_DECK,
        glam::Vec2::new(opening - 20.0, deckhouse + 0.4)
    ));
    assert!(point_on_deck(
        GANGWAY_DECK,
        glam::Vec2::new(200.0, deckhouse + 0.4)
    ));
    let built = layout::build_ship().expect("layout");
    assert!(built.rooms.iter().any(|room| {
        room.deck == 2
            && room.name == "Gangway"
            && room
                .polygon
                .iter()
                .any(|point| (GANGWAY_X0..=GANGWAY_X1).contains(&point[0]))
    }));
}

#[cfg(test)]
#[test]
fn public_voids() {
    let pearl = glam::Vec2::new(PEARL_X, PEARL_Y);
    let radius = PEARL_DIAMETER_M * 0.5;
    for deck in [5_usize, 6] {
        assert!(!point_on_deck(deck, pearl), "deck {deck} misses the Pearl");
        assert!(point_on_deck(
            deck,
            pearl + glam::Vec2::new(radius + 1.0, 0.0)
        ));
        for step in 0..8 {
            let angle = step as f32 / 8.0 * std::f32::consts::TAU;
            let inside = pearl + glam::Vec2::new(angle.cos(), angle.sin()) * (radius - 0.4);
            assert!(
                !point_on_deck(deck, inside),
                "deck {deck} Pearl is not round"
            );
        }
    }
    assert!(
        point_on_deck(4, pearl),
        "deck 4 stays solid under the Pearl"
    );
    let park = glam::Vec2::new((PARK_X0 + PARK_X1) * 0.5, (PARK_Y0 + PARK_Y1) * 0.5);
    assert!(point_on_deck(14, park));
    let openings = [
        (14_usize, glam::Vec2::new(47.0, 32.0)),
        (7, glam::Vec2::new(94.0, 33.0)),
        (16, glam::Vec2::new(152.0, 19.0)),
        (15, glam::Vec2::new(110.0, 17.0)),
        (19, glam::Vec2::new(92.0, 27.0)),
    ];
    for (deck, point) in openings {
        assert!(
            deck_hull(deck)
                .outlines
                .iter()
                .any(|ring| point_in_polygon(point, ring)),
            "deck {deck} pool tank is outside the shell"
        );
        assert!(
            !point_on_deck(deck, point),
            "deck {deck} pool tank is still deck"
        );
    }
    assert!(point_on_deck(14, glam::Vec2::new(172.0, 32.5)));
    let hull = deck_hull(14);
    let bow = hull
        .outlines
        .iter()
        .find(|ring| ring.iter().any(|point| point.x > 320.0))
        .expect("AquaDome bow");
    assert!(bow.iter().any(|point| point.x > 290.0));
    assert!(point_in_polygon(glam::Vec2::new(298.0, 33.0), bow));
    assert!(point_in_polygon(glam::Vec2::new(274.0, 24.0), bow));
    assert!(point_in_polygon(glam::Vec2::new(322.0, 42.0), bow));
}

#[cfg(test)]
#[test]
fn central_park_is_open_above_its_floor() {
    let park = glam::Vec2::new((PARK_X0 + PARK_X1) * 0.5, (PARK_Y0 + PARK_Y1) * 0.5);
    assert!(point_on_deck(8, park));
    assert!(!point_on_deck(9, park));
    assert!(!point_on_deck(13, park));
    assert!(point_on_deck(14, park));
}
