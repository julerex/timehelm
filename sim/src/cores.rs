//! Aft and forward cores. Each core is a stair shaft beside an elevator shaft,
//! on one plan point. The escalator is only on the promenade decks.

#[derive(Clone, Copy, Debug)]
pub struct Footprint {
    pub name: &'static str,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

pub const AFT_STAIR: Footprint = Footprint {
    name: "Aft stair",
    x0: 72.0,
    y0: 26.0,
    x1: 77.0,
    y1: 36.0,
};

pub const AFT_ELEVATOR: Footprint = Footprint {
    name: "Aft elevator",
    x0: 77.0,
    y0: 26.0,
    x1: 82.0,
    y1: 36.0,
};

pub const FWD_STAIR: Footprint = Footprint {
    name: "Forward stair",
    x0: 258.0,
    y0: 26.0,
    x1: 263.0,
    y1: 36.0,
};

pub const FWD_ELEVATOR: Footprint = Footprint {
    name: "Forward elevator",
    x0: 263.0,
    y0: 26.0,
    x1: 268.0,
    y1: 36.0,
};

/// Forward shaft stops before deck index 19.
pub const FWD_LAST_DECK: u8 = 18;

pub const ESCALATOR: Footprint = Footprint {
    name: "Escalator",
    x0: 258.0,
    y0: 18.0,
    x1: 268.0,
    y1: 26.0,
};

pub fn escalator_deck(deck: u8) -> bool {
    matches!(deck, 2 | 4 | 5)
}
