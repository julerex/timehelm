//! Main vertical zones. Each cell is at most 48 m by 48 m and 1600 m².
//!
//! Transverse cuts sit in the cabin-module gaps from TH-ARCH-3, so a berth
//! polygon never crosses one. The same x positions run the full height,
//! including below the bulkhead deck. The longitudinal cut is the starboard
//! edge of the spine, which is also the inboard edge of the generator hall.

use crate::hull::{SHIP_BEAM_M, SHIP_LENGTH_M};

/// First deck whose floor is above the 9.25 m waterline. Deck spacing stays 3 m.
pub const BULKHEAD_DECK: usize = 3;

/// Fore-aft cuts, in metres from the transom. Not including the stem and stern.
pub const TRANSVERSE_CUTS_M: [f32; 11] = [
    40.0, 44.625, 82.0, 113.3405, 139.182, 170.827, 202.4725, 233.625, 260.166, 300.166, 340.166,
];

/// Athwartship cut, the spine's starboard edge.
pub const LONGITUDINAL_CUT_M: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

/// Zone rectangles for every deck. The cuts do not change with the deck.
pub fn zones() -> Vec<Zone> {
    let mut xs = Vec::with_capacity(TRANSVERSE_CUTS_M.len() + 2);
    xs.push(0.0);
    xs.extend(TRANSVERSE_CUTS_M);
    xs.push(SHIP_LENGTH_M);
    let ys = [0.0, LONGITUDINAL_CUT_M, SHIP_BEAM_M];
    let mut cells = Vec::with_capacity((xs.len() - 1) * (ys.len() - 1));
    for span in xs.windows(2) {
        for band in ys.windows(2) {
            cells.push(Zone {
                x0: span[0],
                x1: span[1],
                y0: band[0],
                y1: band[1],
            });
        }
    }
    cells
}

/// Index of the zone containing `(x, y)`. A point on a cut belongs to the aft or starboard cell.
pub fn zone_of(x: f32, y: f32) -> (usize, usize) {
    let along = TRANSVERSE_CUTS_M.iter().take_while(|cut| x > **cut).count();
    let across = usize::from(y > LONGITUDINAL_CUT_M);
    (along, across)
}

/// True when `point` lies on a zone cut, within the width of a drawn bulkhead.
pub fn on_zone_cut(point: [f32; 2]) -> bool {
    let on_frame = TRANSVERSE_CUTS_M
        .iter()
        .any(|cut| (point[0] - cut).abs() < 0.2);
    let on_spine = (point[1] - LONGITUDINAL_CUT_M).abs() < 0.2;
    on_frame || on_spine
}
