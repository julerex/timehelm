//! Hotel support plant: generation, fuel, water, sewage, HVAC, and trips.
//!
//! Loads that scale with people use the living crew on this world. The published
//! desalination batch stays 450 L. The ship plant multiplies that batch, and the
//! matching transfer and treatment rates, so daytime production covers hotel
//! water while the night watch is asleep. Renewable food uses the same idea:
//! bakery, galley, composting, hydroponics, and fishing keep their published
//! recipes and rates, and the ship multiplies the output so those stations
//! remain a supplement beside the weekly tender.

use serde::{Deserialize, Serialize};

use crate::florida::{is_night_minute, POPULATION};
use crate::kinds::RoomKind;
use crate::world::{Room, STEP_SECONDS};

/// Icon of the Seas installed sets: three 14V46DF and three 12V46DF.
pub const ENGINE_NAMEPLATE_KW: [f64; 6] =
    [16_030.0, 13_740.0, 16_030.0, 13_740.0, 16_030.0, 13_740.0];
/// Two 307 t LNG tanks.
pub const LNG_ENDOWMENT_KG: f64 = 614_000.0;
/// Dual-fuel LNG burn at hotel load, kilograms per kilowatt-hour.
pub const LNG_KG_PER_KWH: f64 = 0.155;
/// Keep one spare set spinning above the hotel load.
pub const SPINNING_RESERVE: f64 = 1.15;
pub const EMERGENCY_KW: f64 = 800.0;
pub const HVAC_BASE_KW: f64 = 420.0;
pub const HVAC_KW_PER_PERSON: f64 = 1.2;
pub const HOTEL_BASE_KW: f64 = 160.0;
pub const HOTEL_KW_PER_PERSON: f64 = 0.35;
pub const REFRIGERATION_KW: f64 = 45.0;
pub const WATER_PUMP_KW: f64 = 18.0;
pub const WASTE_PLANT_KW: f64 = 55.0;
/// Cruise hotel water, litres per living person per day.
pub const HOTEL_WATER_L_PER_PERSON_DAY: f64 = 250.0;
/// Drinking allowance used by the water-days figure, litres per person per day.
pub const DRINK_L_PER_PERSON_DAY: f64 = 3.0;
pub const SEWAGE_FRACTION: f64 = 1.0;
pub const HYDRO_IRRIGATION_L_PER_M2_DAY: f64 = 3.0;
pub const WASTE_TREAT_L_PER_MIN: f64 = 80.0;
pub const WATER_TRANSFER_L_PER_MIN: f64 = 2_000.0;
/// Published desalination batch, litres of fresh water.
pub const DESAL_BATCH_FRESH_L: f64 = 450.0;
const DESAL_BATCH_MINUTES: f64 = 30.0;
/// Florida night is 22:00 to 06:00, so the plant has a 16-hour day.
const DAY_MINUTES: f64 = 16.0 * 60.0;
/// Extra daytime output so walking to the plant does not drain the store.
const WATER_PLANT_MARGIN: f64 = 1.25;

/// Scale one desalination room so 16 daytime hours replace a day of hotel
/// water and drinking water for everyone aboard.
pub fn water_plant_scale() -> f64 {
    let daily = POPULATION as f64 * (HOTEL_WATER_L_PER_PERSON_DAY + DRINK_L_PER_PERSON_DAY);
    let daytime = (DAY_MINUTES / DESAL_BATCH_MINUTES) * DESAL_BATCH_FRESH_L;
    (daily / daytime * WATER_PLANT_MARGIN).max(1.0)
}

/// Litres one living person uses in a day, hotel water plus the drinking allowance.
pub fn water_l_per_person_day() -> f64 {
    HOTEL_WATER_L_PER_PERSON_DAY + DRINK_L_PER_PERSON_DAY
}

/// Edible kilograms one person needs in a day. Food-days divide by this.
pub const FOOD_KG_PER_PERSON_DAY: f64 = 0.6;
/// Fish or vegetables one person eats in a day after bread and meals are gone.
/// Hunger rises 1.0 per day. A 0.20 kg bite relieves 0.25, so four bites cover it.
pub const FOOD_FALLBACK_KG_PER_PERSON_DAY: f64 = 0.80;
/// Published hydroponic harvest, kilograms of vegetables per square metre.
pub const HYDRO_YIELD_KG_PER_M2: f64 = 0.12;
/// Published hydroponic cycle, staffed days.
pub const HYDRO_CYCLE_DAYS: f64 = 28.0;
/// Published catch, kilograms per fisher who is present for a full day.
pub const FISH_KG_PER_FISHER_DAY: f64 = 8.0;
/// Extra daytime food so walks to the galley do not empty the store.
const FOOD_PLANT_MARGIN: f64 = 1.25;
/// An 8-hour watch, in minutes.
const WATCH_MINUTES: u32 = 8 * 60;

/// Minutes one watch is on duty outside Florida night.
pub fn watch_duty_minutes(offset_min: u32) -> u32 {
    (0..1440)
        .filter(|&minute| !is_night_minute(minute) && on_watch(offset_min, minute))
        .count() as u32
}

fn on_watch(offset_min: u32, minute_of_day: u32) -> bool {
    (minute_of_day + offset_min) % 1440 < WATCH_MINUTES
}

/// Scale renewable food so staffed daytime harvest covers the supplement share
/// of the fallback diet. The weekly tender brings the rest. `unscaled_kg_per_day`
/// is hydroponics plus fishing at the published rates, counting only watches
/// that fall outside Florida night.
pub fn food_plant_scale(unscaled_kg_per_day: f64) -> f64 {
    let daily = crate::economy::supplement_kg_per_day();
    (daily / unscaled_kg_per_day.max(1e-6) * FOOD_PLANT_MARGIN).max(1.0)
}

pub const ENGINE_REPAIR_MINUTES: u32 = 30;
/// About one trip per set in two weeks of minutes.
const TRIP_PERIOD_MINUTES: u64 = 20_160;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineSet {
    pub room_id: u32,
    pub nameplate_kw: f64,
    pub online: bool,
    pub tripped: bool,
    pub repair_minutes: u32,
}

/// Unirrigated crop stress, persisted with the plant so old crop rows stay valid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CropStress {
    pub room_id: u32,
    pub stress_days: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SupportPlant {
    pub engines: Vec<EngineSet>,
    pub switchgear_ok: bool,
    pub hvac_ok: bool,
    pub emergency_online: bool,
    /// Cabin air, degrees Celsius. A save from before this field loads as 0 and hydrates to 22.
    #[serde(default)]
    pub cabin_temp_c: f64,
    #[serde(default)]
    pub crop_stress: Vec<CropStress>,
    #[serde(default)]
    pub labor_minutes_today: f64,
    #[serde(default)]
    pub labor_hours_yesterday: f64,
    #[serde(default)]
    pub lng_burned_today_kg: f64,
    #[serde(default)]
    pub lng_burned_yesterday_kg: f64,
    /// Closed-day LNG burn waiting for the Midgard energy journal, kilograms.
    /// Catch-up across more than one midnight adds each closed day here.
    #[serde(default)]
    pub lng_burn_unposted_kg: f64,
    #[serde(default)]
    pub scarcity_index: f64,
    #[serde(default)]
    pub last_process_day: i64,
    /// True after opening household consumables have been placed on this world.
    #[serde(default)]
    pub consumables_ready: bool,
}

impl Default for SupportPlant {
    fn default() -> Self {
        Self {
            engines: Vec::new(),
            switchgear_ok: true,
            hvac_ok: true,
            emergency_online: false,
            cabin_temp_c: 22.0,

            crop_stress: Vec::new(),
            labor_minutes_today: 0.0,
            labor_hours_yesterday: 0.0,
            lng_burned_today_kg: 0.0,
            lng_burned_yesterday_kg: 0.0,
            lng_burn_unposted_kg: 0.0,
            scarcity_index: 1.0,
            last_process_day: 0,
            consumables_ready: false,
        }
    }
}

impl SupportPlant {
    pub fn from_rooms(rooms: &[Room]) -> Self {
        let mut engines: Vec<EngineSet> = rooms
            .iter()
            .filter(|room| room.kind == RoomKind::Engineering && room.name == "Engine")
            .map(|room| EngineSet {
                room_id: room.id,
                nameplate_kw: 0.0,
                online: true,
                tripped: false,
                repair_minutes: 0,
            })
            .collect();
        engines.sort_by_key(|engine| engine.room_id);
        for (engine, nameplate) in engines.iter_mut().zip(ENGINE_NAMEPLATE_KW) {
            engine.nameplate_kw = nameplate;
        }
        Self {
            engines,
            switchgear_ok: rooms.iter().any(|room| room.kind == RoomKind::Electrical),
            hvac_ok: true,
            emergency_online: false,
            cabin_temp_c: 22.0,

            crop_stress: Vec::new(),
            labor_minutes_today: 0.0,
            labor_hours_yesterday: 0.0,
            lng_burned_today_kg: 0.0,
            lng_burned_yesterday_kg: 0.0,
            lng_burn_unposted_kg: 0.0,
            scarcity_index: 1.0,
            last_process_day: 0,
            consumables_ready: false,
        }
    }

    pub fn available_main_kw(&self) -> f64 {
        if !self.switchgear_ok {
            return 0.0;
        }
        self.engines
            .iter()
            .filter(|engine| engine.online && !engine.tripped)
            .map(|engine| engine.nameplate_kw)
            .sum()
    }

    pub fn dispatch(&mut self, demand_kw: f64, fuel_kg: f64) {
        if fuel_kg <= 1e-9 || !self.switchgear_ok {
            for engine in &mut self.engines {
                engine.online = false;
            }
            self.emergency_online = true;
            return;
        }
        self.emergency_online = false;
        let target = (demand_kw.max(0.0) * SPINNING_RESERVE).max(ENGINE_NAMEPLATE_KW[1]);
        let mut remaining = target;
        for engine in &mut self.engines {
            if engine.tripped {
                engine.online = false;
                continue;
            }
            if remaining > 0.0 {
                engine.online = true;
                remaining -= engine.nameplate_kw;
            } else {
                engine.online = false;
            }
        }
        if self.available_main_kw() <= 1e-9 {
            self.emergency_online = true;
        }
    }

    pub fn maybe_trip(&mut self, seed: u64, tick_unix: i64) {
        let minute = (tick_unix / STEP_SECONDS).unsigned_abs();
        for (index, engine) in self.engines.iter_mut().enumerate() {
            if engine.tripped || !engine.online {
                continue;
            }
            if trip_due(seed, minute, index as u64) {
                engine.tripped = true;
                engine.online = false;
                engine.repair_minutes = 0;
            }
        }
        if self.switchgear_ok && trip_due(seed ^ 0x51c7, minute, 99) {
            self.switchgear_ok = false;
        }
        if self.hvac_ok && trip_due(seed ^ 0x4ac, minute, 77) {
            self.hvac_ok = false;
        }
    }
}

pub fn kwh_for_step(kw: f64) -> f64 {
    kw * (STEP_SECONDS as f64) / 3600.0
}

pub fn living_hotel_water_l(living: usize) -> f64 {
    living as f64 * HOTEL_WATER_L_PER_PERSON_DAY / 1440.0
}

pub fn irrigation_l(area_m2: f64) -> f64 {
    area_m2 * HYDRO_IRRIGATION_L_PER_M2_DAY / 1440.0
}

fn trip_due(seed: u64, minute: u64, salt: u64) -> bool {
    mix(seed, minute, salt).is_multiple_of(TRIP_PERIOD_MINUTES)
}

fn mix(seed: u64, minute: u64, salt: u64) -> u64 {
    let mut value = seed
        ^ minute.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ salt.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value ^= value >> 30;
    value = value.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::World;

    #[test]
    fn six_icon_engines_and_two_lng_tanks_are_the_plant() {
        let world = World::generate(1, 1_700_000_000).expect("layout");
        assert_eq!(world.support.engines.len(), 6);
        let installed: f64 = world
            .support
            .engines
            .iter()
            .map(|engine| engine.nameplate_kw)
            .sum();
        assert!((installed - 89_310.0).abs() < 1e-6, "installed {installed}");
        assert!((world.total(crate::kinds::Good::LngKg) - LNG_ENDOWMENT_KG).abs() < 1e-6);
        assert!(world.support.switchgear_ok);
    }

    #[test]
    fn florida_night_leaves_eighteen_fisher_watch_hours() {
        let hours: f64 = (0..4)
            .map(|index| f64::from(watch_duty_minutes((index % 3) * 480)) / 60.0)
            .sum();
        assert!(
            (hours - 18.0).abs() < 1e-9,
            "four fishers have {hours} watch-hours"
        );
        assert_eq!(watch_duty_minutes(0), 120);
        assert_eq!(watch_duty_minutes(480), 360);
        assert_eq!(watch_duty_minutes(960), 480);
    }

    #[test]
    fn dispatch_starts_sets_until_the_hotel_load_and_reserve_are_covered() {
        let mut plant = SupportPlant {
            engines: ENGINE_NAMEPLATE_KW
                .iter()
                .enumerate()
                .map(|(index, nameplate_kw)| EngineSet {
                    room_id: index as u32,
                    nameplate_kw: *nameplate_kw,
                    online: false,
                    tripped: false,
                    repair_minutes: 0,
                })
                .collect(),
            switchgear_ok: true,
            hvac_ok: true,
            emergency_online: false,
            ..SupportPlant::default()
        };
        plant.dispatch(900.0, 1_000.0);
        let online = plant.engines.iter().filter(|engine| engine.online).count();
        assert!(online >= 1);
        assert!(plant.available_main_kw() + 1e-9 >= 900.0 * SPINNING_RESERVE);
        plant.dispatch(900.0, 0.0);
        assert_eq!(plant.available_main_kw(), 0.0);
        assert!(plant.emergency_online);
    }
}
