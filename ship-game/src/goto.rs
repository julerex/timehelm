//! Named ship locations for the G goto palette.

use bevy::prelude::*;
use sim::{polygon_centroid, RoomView, WorldSnapshot, DECK_HEIGHT_M, DECK_NAMES};

/// How many suggestions the palette shows at once.
pub const SUGGESTION_LIMIT: usize = 8;

/// One place the camera target can jump to.
#[derive(Clone, Debug, PartialEq)]
pub struct GotoLocation {
    pub name: String,
    pub label: String,
    pub deck: usize,
    pub target: Vec3,
}

/// Open goto palette: typed query, ranked suggestions, and the highlighted row.
#[derive(Resource, Debug, Default)]
pub struct GotoPalette {
    pub open: bool,
    pub query: String,
    pub selected: usize,
    pub locations: Vec<GotoLocation>,
}

impl GotoPalette {
    pub fn suggestions(&self) -> Vec<GotoLocation> {
        suggest_locations(&self.locations, &self.query)
    }

    pub fn visible_suggestions(&self) -> Vec<GotoLocation> {
        visible_window(&self.suggestions(), self.selected)
    }

    pub fn chosen(&self) -> Option<GotoLocation> {
        let suggestions = self.suggestions();
        suggestions
            .get(self.selected.min(suggestions.len().saturating_sub(1)))
            .cloned()
    }

    pub fn open_with(&mut self, locations: Vec<GotoLocation>) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.locations = locations;
    }

    pub fn refresh_locations(&mut self, locations: Vec<GotoLocation>) {
        self.locations = locations;
        let last = self.suggestions().len().saturating_sub(1);
        self.selected = self.selected.min(last);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }
}

/// Decks, named rooms, stairs, and other layout names from a live snapshot.
pub fn locations_from_snapshot(snapshot: &WorldSnapshot) -> Vec<GotoLocation> {
    let mut locations = snapshot
        .decks
        .iter()
        .map(|deck| GotoLocation {
            name: deck.name.clone(),
            label: deck.name.clone(),
            deck: deck.index as usize,
            target: deck_target(deck.index as usize),
        })
        .collect::<Vec<_>>();
    if locations.is_empty() {
        locations = fallback_deck_locations();
    }
    locations.extend(snapshot.rooms.iter().map(|room| {
        let deck_name = snapshot
            .decks
            .iter()
            .find(|deck| deck.index == room.deck)
            .map(|deck| deck.name.as_str())
            .unwrap_or_else(|| deck_label(room.deck as usize));
        room_location(room, deck_name)
    }));
    locations.extend(
        crate::island_view::island_goto_targets().map(|(name, target)| GotoLocation {
            name: name.to_string(),
            label: name.to_string(),
            deck: 0,
            target,
        }),
    );
    locations
}

/// Deck names alone, used before the snapshot arrives.
pub fn fallback_deck_locations() -> Vec<GotoLocation> {
    DECK_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| GotoLocation {
            name: (*name).to_string(),
            label: (*name).to_string(),
            deck: index,
            target: deck_target(index),
        })
        .collect()
}

pub fn locations_for_world(snapshot: Option<&WorldSnapshot>) -> Vec<GotoLocation> {
    snapshot
        .map(locations_from_snapshot)
        .unwrap_or_else(fallback_deck_locations)
}

/// Rank locations whose names contain `query`. An empty query lists decks first.
/// Identical names on the same deck collapse to the first match.
/// A query with more than one word also matches the deck shown in the label.
pub fn suggest_locations(locations: &[GotoLocation], query: &str) -> Vec<GotoLocation> {
    let needle = query.trim().to_lowercase();
    let mut ranked: Vec<(u8, usize, &GotoLocation)> = locations
        .iter()
        .enumerate()
        .filter_map(|(index, location)| {
            rank_query(location, &needle).map(|rank| (rank, index, location))
        })
        .collect();
    ranked.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let mut seen = Vec::new();
    let mut suggestions = Vec::new();
    for (_, _, location) in ranked {
        let key = (location.deck, location.name.to_lowercase());
        if seen.iter().any(|existing| existing == &key) {
            continue;
        }
        seen.push(key);
        suggestions.push(location.clone());
    }
    suggestions
}

/// Keep the highlighted row inside the eight lines the palette draws.
pub fn visible_window(suggestions: &[GotoLocation], selected: usize) -> Vec<GotoLocation> {
    if suggestions.is_empty() {
        return Vec::new();
    }
    let selected = selected.min(suggestions.len() - 1);
    let start = if selected < SUGGESTION_LIMIT {
        0
    } else {
        selected + 1 - SUGGESTION_LIMIT
    };
    suggestions
        .iter()
        .skip(start)
        .take(SUGGESTION_LIMIT)
        .cloned()
        .collect()
}

fn rank_query(location: &GotoLocation, needle: &str) -> Option<u8> {
    if let Some(rank) = rank_match(&location.name, needle) {
        return Some(rank);
    }
    let tokens = query_tokens(needle);
    if tokens.len() < 2 {
        return None;
    }
    let label = location.label.to_lowercase();
    tokens
        .iter()
        .all(|token| label_has_token(&label, token))
        .then_some(4)
}

fn query_tokens(text: &str) -> Vec<&str> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect()
}

fn label_has_token(label: &str, token: &str) -> bool {
    query_tokens(label).into_iter().any(|word| {
        if token.chars().all(|ch| ch.is_ascii_digit()) {
            word == token
        } else {
            word.starts_with(token)
        }
    })
}

fn rank_match(label: &str, needle: &str) -> Option<u8> {
    if needle.is_empty() {
        return Some(0);
    }
    let hay = label.to_lowercase();
    if hay == needle {
        Some(0)
    } else if hay.starts_with(needle) {
        Some(1)
    } else if hay
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| word.starts_with(needle))
    {
        Some(2)
    } else if hay.contains(needle) {
        Some(3)
    } else {
        None
    }
}

fn room_location(room: &RoomView, deck_name: &str) -> GotoLocation {
    let (x, y) = polygon_centroid(&room.polygon);
    let deck = room.deck as usize;
    GotoLocation {
        name: room.name.clone(),
        label: format!("{} - {deck_name}", room.name),
        deck,
        target: Vec3::new(x, y, (deck as f32 + 0.45) * DECK_HEIGHT_M),
    }
}

fn deck_target(deck: usize) -> Vec3 {
    Vec3::new(
        sim::SHIP_LENGTH_M * 0.5,
        sim::SHIP_BEAM_M * 0.5,
        (deck as f32 + 0.45) * DECK_HEIGHT_M,
    )
}

fn deck_label(deck: usize) -> &'static str {
    DECK_NAMES.get(deck).copied().unwrap_or("Deck")
}

/// Map a physical key to the character it types in the palette.
pub fn typed_char(key: KeyCode) -> Option<char> {
    Some(match key {
        KeyCode::KeyA => 'a',
        KeyCode::KeyB => 'b',
        KeyCode::KeyC => 'c',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyI => 'i',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::KeyM => 'm',
        KeyCode::KeyN => 'n',
        KeyCode::KeyO => 'o',
        KeyCode::KeyP => 'p',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyR => 'r',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyU => 'u',
        KeyCode::KeyV => 'v',
        KeyCode::KeyW => 'w',
        KeyCode::KeyX => 'x',
        KeyCode::KeyY => 'y',
        KeyCode::KeyZ => 'z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        KeyCode::Space => ' ',
        KeyCode::Minus => '-',
        KeyCode::Quote => '\'',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::World;

    fn live_locations() -> Vec<GotoLocation> {
        let world = World::generate(1, 0).expect("layout");
        locations_from_snapshot(&world.snapshot())
    }

    #[test]
    fn suggestions_include_named_rooms_and_decks() {
        let locations = live_locations();
        assert!(locations
            .iter()
            .any(|location| location.label == "Deck 8 Central Park"));
        assert!(locations
            .iter()
            .any(|location| location.label.starts_with("Bridge - ")));
        assert!(locations
            .iter()
            .any(|location| location.label.starts_with("Central Park - ")));
        assert!(locations
            .iter()
            .any(|location| location.label.starts_with("Aft stair - ")));
        assert!(locations
            .iter()
            .any(|location| location.label == "Deck 3 Hospital"));
        assert!(locations
            .iter()
            .any(|location| location.label.starts_with("Hospital - ")));
        assert!(locations
            .iter()
            .any(|location| location.name == "Emergency Centre"));
        assert!(locations.iter().any(|location| location.name == "MRI"));

        let decks = suggest_locations(&locations, "central park");
        assert!(decks
            .iter()
            .any(|location| location.label == "Deck 8 Central Park"));

        let hospital = suggest_locations(&locations, "hospital");
        assert!(hospital
            .iter()
            .any(|location| location.label == "Deck 3 Hospital" || location.name == "Hospital"));

        let bridge = suggest_locations(&locations, "bridge");
        assert_eq!(bridge[0].label, "Bridge - Deck 12 Bridge");
        assert_eq!(bridge[0].deck, 12);
        assert!(bridge
            .iter()
            .all(|location| { location.name.to_lowercase().contains("bridge") }));
        assert!(!bridge.iter().any(|location| location.name == "Aft stair"));
    }

    #[test]
    fn empty_query_lists_decks_first() {
        let locations = live_locations();
        let suggestions = suggest_locations(&locations, "");
        assert!(suggestions.len() > SUGGESTION_LIMIT);
        assert_eq!(suggestions[0].label, "Machinery");
        assert_eq!(suggestions[7].label, "Deck 7 Surfside");
        let visible = visible_window(&suggestions, 0);
        assert_eq!(visible.len(), SUGGESTION_LIMIT);
        assert_eq!(visible[0].label, "Machinery");
    }

    #[test]
    fn repeated_stairs_can_reach_later_decks() {
        let locations = live_locations();
        let stairs = suggest_locations(&locations, "aft stair");
        assert!(stairs.len() > SUGGESTION_LIMIT);
        assert!(stairs.iter().any(|location| location.deck == 12));
        let later = visible_window(&stairs, stairs.len() - 1);
        assert_eq!(
            later.last().map(|location| location.deck),
            Some(stairs[stairs.len() - 1].deck)
        );

        let narrowed = suggest_locations(&locations, "aft stair deck 12");
        assert!(narrowed
            .iter()
            .any(|location| { location.name == "Aft stair" && location.deck == 12 }));
        assert!(narrowed
            .iter()
            .all(|location| location.label.to_lowercase().contains("deck 12")));

        let deck_two = suggest_locations(&locations, "aft stair deck 2");
        assert!(deck_two
            .iter()
            .any(|location| { location.name == "Aft stair" && location.deck == 2 }));
        assert!(!deck_two.iter().any(|location| location.deck == 12));
        assert!(!deck_two.iter().any(|location| location.deck == 20));
    }

    #[test]
    fn punctuated_queries_match_named_rooms() {
        let locations = live_locations();
        let giovanni = suggest_locations(&locations, "giovanni's deck 6");
        assert!(giovanni
            .iter()
            .any(|location| { location.name == "Giovanni's" && location.deck == 6 }));

        let sorrento = suggest_locations(&locations, "sorrento's deck 5");
        assert!(sorrento
            .iter()
            .any(|location| { location.name == "Sorrento's" && location.deck == 5 }));

        let waters = suggest_locations(&locations, "water's edge deck 7");
        assert!(waters
            .iter()
            .any(|location| { location.name == "Water's Edge" && location.deck == 7 }));

        let bridge = suggest_locations(&locations, "bridge - deck 12");
        assert!(bridge
            .iter()
            .any(|location| { location.name == "Bridge" && location.deck == 12 }));
    }
}
