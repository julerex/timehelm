//! Server-authoritative ship simulation.
//!
//! The world is a deck of rooms in metres, not a 1 m cell lattice. Time advances
//! one sim second per real second. Callers persist [`World`] and only the server
//! should call [`World::step`].

mod command;
mod fittings;
mod geom;
mod hull;
mod kinds;
mod layout;
mod proto;
mod recipes;
mod world;

pub use command::{authorize, Command, Role, ViewOnly};
pub use fittings::{cabin_fittings, contents_label, fitting_inside_room, Fitting, FittingKind};
pub use geom::{polygon_area, polygon_centroid, segment_crosses_span, shared_edge_span, EdgeSpan};
pub use hull::{
    beam_for_deck, deck_hull, deck_hull_polygon, deck_hull_polygon_upper, hull_for_deck,
    point_in_polygon, point_on_deck, rect_on_deck, DeckHull, DECKHOUSE_BEAM_M, DRAFT_M,
    INNER_BOTTOM_M, MACHINERY_FLOOR_M, PARK_X0, PARK_X1, PARK_Y0, PARK_Y1, SHIP_BEAM_M,
    SHIP_LENGTH_M, UPPER_DECK_START, WATERLINE_BEAM_M,
};
pub use kinds::{Activity, Department, Good, PowerClass, RoomKind, Skill};
pub use layout::{DECK_COUNT, DECK_HEIGHT_M, DECK_NAMES};
pub use proto::{
    format_unix_utc, respond_to_client, ClientMessage, CommunityTotals, CrewView, RoomView,
    ServerMessage, StockView, WorldDelta, WorldSnapshot,
};
pub use recipes::{recipe, Recipe, RecipeId, ENVIRONMENTAL_SINK, ENVIRONMENTAL_SOURCE};
pub use world::{
    allocate_power, CrewMember, Crop, Deck, Door, Job, MemoryStore, PowerReport, Room, Station,
    Stock, World, STEP_SECONDS, WALK_METRES_PER_SECOND,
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
